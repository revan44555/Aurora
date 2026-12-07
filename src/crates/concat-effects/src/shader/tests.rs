// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Regression tests for this module.

    use super::*;

    fn manifest(params: &str) -> Manifest {
        Manifest::parse(&format!(
            r#"
format = 2
[effect]
id = "test.thing"
name = "Thing"
kind = "effect"
{params}
[wgsl]
entry = "effect.wgsl"
"#
        ))
        .expect("a valid manifest")
    }

    #[test]
    fn a_body_is_stitched_checked_and_laid_out() {
        let manifest = manifest(
            r#"
[[param]]
key = "amount"
label = "Amount"
min = 0
max = 1
default = 0.25

[[param]]
key = "radius"
label = "Radius"
min = 0
max = 10
default = 2
"#,
        );
        let shader = Shader::compile(
            &manifest,
            r#"
struct Params { radius: f32, amount: f32 }
fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    return vec4<f32>(c.rgb * params.amount + params.radius * 0.0, c.a);
}
"#,
        )
        .expect("compiles");
        assert!(shader.key.starts_with("test.thing@1#"), "{}", shader.key);
        assert!(shader.source().contains("fn fs_main"));
        // radius first at 0, amount at 4; the buffer padded to sixteen.
        let mut values = BTreeMap::new();
        values.insert("amount".to_owned(), 0.5);
        let bytes = shader.params_bytes(&values, &manifest.params);
        assert_eq!(bytes.len(), 16);
        assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 2.0);
        assert_eq!(f32::from_le_bytes(bytes[4..8].try_into().unwrap()), 0.5);
    }

    fn linear_manifest(kind: &str, table: &str) -> Manifest {
        Manifest::parse(&format!(
            "format = 2\n[effect]\nid = \"test.light\"\nname = \"Light\"\nkind = \"{kind}\"\n[{table}]\nentry = \"effect.wgsl\"\n"
        ))
        .expect("a valid manifest")
    }

    /// A format 2 shader samples the working space with nothing between it
    /// and the texture, is mixed back in light, and is given the
    /// scene-linear library in place of the display-referred one, whose
    /// helpers clip; a format 1 shader keeps the wrapper and the library it
    /// was written against.
    #[test]
    fn the_format_picks_the_edition_of_the_contract() {
        let linear = Shader::compile(
            &linear_manifest("effect", "wgsl"),
            "fn effect(uv: vec2<f32>) -> vec4<f32> {
                let c = sample(uv);
                let graded = saturation(contrast(exposure(c.rgb, 1.0), 1.2), 0.9);
                return vec4<f32>(from_log(to_log(graded)) * luma(vec3<f32>(MID_GREY)), c.a);
            }",
        )
        .expect("the scene-linear library is there");
        assert_eq!(
            Contract::of(&linear_manifest("effect", "wgsl")),
            Contract::Linear
        );
        assert!(!linear.source().contains("legacy_"), "no wrapper");
        assert!(
            linear
                .source()
                .contains("return held(mix(base, treated, clamp(frame.intensity, 0.0, 1.0)));"),
            "mixed in light, and held to what half floats store"
        );
        let clipping = Shader::compile(
            &linear_manifest("effect", "wgsl"),
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(s_curve(sample(uv).rgb, 1.0), 1.0); }",
        );
        assert!(clipping.is_err(), "a display-referred helper is not given");

        let old = Manifest::parse(
            "[effect]\nid = \"test.old\"\nname = \"Old\"\nkind = \"effect\"\n\
             [wgsl]\nentry = \"effect.wgsl\"\n",
        )
        .expect("format 1 still parses, for the looks it upgrades");
        let refused = Shader::compile(
            &old,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        )
        .expect_err("a format 1 picture is no longer drawn");
        assert!(refused.contains("format 1"), "{refused}");

        let log = Manifest::parse(
            "format = 2\n[effect]\nid = \"test.log\"\nname = \"Log\"\nkind = \"filter\"\n\
             [wgsl]\nentry = \"effect.wgsl\"\nspace = \"log\"\n",
        )
        .expect("a valid manifest");
        assert_eq!(Contract::of(&log), Contract::Log);
        let table = Shader::compile(
            &log,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { let c = sample(uv); return vec4<f32>(look(c.rgb), c.a); }",
        )
        .expect("a table read in log");
        assert!(
            table
                .source()
                .contains("return vec4<f32>(to_log(c.rgb), c.a);")
                && table.source().contains("from_log(treated.rgb)"),
            "sampled in log and taken back into light"
        );

        let transition = TransitionShader::compile(
            &linear_manifest("transition", "transition"),
            "fn transition(uv: vec2<f32>, progress: f32) -> vec4<f32> {
                return mix(from_at(uv), to_at(uv), progress) * exp2(0.0) + vec4<f32>(exposure(sample(uv).rgb, 0.0) * 0.0, 0.0);
            }",
        )
        .expect("a scene-linear transition");
        assert!(!transition.source().contains("legacy_"), "no wrapper");
    }

    #[test]
    fn a_package_with_no_knobs_still_binds() {
        let manifest = manifest("");
        let shader = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        )
        .expect("compiles");
        assert_eq!(shader.params_bytes(&BTreeMap::new(), &[]).len(), 16);
    }

    /// A community shader may not bind what the host did not declare,
    /// and may not loop without an end: both are refused at load, before
    /// the package can reach a device. A loop with a way out is fine.
    #[test]
    fn a_hostile_shader_is_refused_at_load() {
        let manifest = manifest("");
        let unbounded = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { var c = sample(uv); loop { c.r = c.r * 0.5; } return c; }",
        );
        assert!(
            unbounded.unwrap_err().contains("no break"),
            "an endless loop"
        );
        let nested = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { var c = sample(uv); for (var i = 0; i < 4; i++) { loop { c.r = c.r * 0.5; } } return c; }",
        );
        assert!(
            nested.unwrap_err().contains("no break"),
            "an endless loop inside a bounded one"
        );
        let extra = Shader::compile(
            &manifest,
            "@group(4) @binding(0) var other: texture_2d<f32>;\nfn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv) + textureSample(other, source_sampler, uv); }",
        );
        assert!(
            extra.unwrap_err().contains("@group(4)"),
            "a binding the host does not provide"
        );
        let bounded = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { var c = sample(uv); var i = 0; loop { i++; if (i > 3) { break; } c.r = c.r * 0.5; } for (var j = 0; j < 2; j++) { c.g = c.g * 0.5; } return c; }",
        );
        assert!(bounded.is_ok(), "{:?}", bounded.err());
    }

    #[test]
    fn a_missing_field_or_a_broken_body_is_refused() {
        let manifest = manifest(
            r#"
[[param]]
key = "amount"
label = "Amount"
"#,
        );
        let missing = Shader::compile(
            &manifest,
            "struct Params { other: f32 }\nfn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        );
        assert!(missing.unwrap_err().contains("no field `amount`"));
        let broken = Shader::compile(
            &manifest,
            "struct Params { amount: f32 }\nfn effect(uv: vec2<f32>) -> vec4<f32> { return nonsense; }",
        );
        assert!(broken.is_err());
        let no_effect = Shader::compile(&manifest, "struct Params { amount: f32 }");
        assert!(no_effect.unwrap_err().contains("fn effect"));
    }

    fn transition_manifest(params: &str) -> Manifest {
        Manifest::parse(&format!(
            r#"
format = 2
[effect]
id = "test.wipe"
name = "Wipe"
kind = "transition"
{params}
[transition]
entry = "effect.wgsl"
"#
        ))
        .expect("a valid manifest")
    }

    #[test]
    fn a_transition_body_is_stitched_over_two_inputs() {
        let manifest = transition_manifest(
            r#"
[[param]]
key = "softness"
label = "Softness"
min = 0
max = 1
default = 0.5
"#,
        );
        let shader = TransitionShader::compile(
            &manifest,
            r#"
struct Params { softness: f32 }
fn transition(uv: vec2<f32>, progress: f32) -> vec4<f32> {
    // Reads both inputs, the shared library, and a knob.
    let a = luma(from_at(uv).rgb) * params.softness;
    return mix(from_at(uv), to_at(uv), clamp(progress, 0.0, 1.0)) + vec4<f32>(vec3<f32>(a * 0.0), 0.0);
}
"#,
        )
        .expect("compiles");
        assert!(shader.key.starts_with("test.wipe@1#"), "{}", shader.key);
        assert!(shader.source().contains("fn fs_main"));
        assert!(shader.source().contains("frame.progress"));
        assert!(shader.source().contains("to_texture"));
        let pass = shader.pass(
            &BTreeMap::from([("softness".to_owned(), 0.5)]),
            &manifest.params,
            0.25,
            None,
        );
        assert_eq!(pass.progress, 0.25);
        assert_eq!(pass.params.len(), 16);
    }

    #[test]
    fn a_transition_without_its_entry_is_refused() {
        let manifest = transition_manifest("");
        let no_entry = TransitionShader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return from_at(uv); }",
        );
        assert!(no_entry.unwrap_err().contains("fn transition"));
    }

    /// A shader may only declare the slots the host fills, as what the
    /// host puts there: an effect has no group 0 binding 2, and a sampler
    /// at group 3 binding 0 is not the reveal map that lives there.
    #[test]
    fn a_binding_of_the_wrong_kind_or_the_wrong_entry_is_refused() {
        let manifest = Manifest::parse(
            "format = 2\n[effect]\nid = \"test.bind\"\nname = \"Bind\"\nkind = \"effect\"\n[wgsl]\nentry = \"effect.wgsl\"\n",
        )
        .expect("a manifest");
        let wrong_kind = Shader::compile(
            &manifest,
            "@group(3) @binding(0) var extra: sampler;\nfn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        );
        let message = wrong_kind.expect_err("a sampler where a picture goes");
        assert!(message.contains("@group(3) @binding(0)"), "{message}");
        assert!(message.contains("2D texture"), "{message}");
        let wrong_entry = Shader::compile(
            &manifest,
            "@group(0) @binding(2) var other: texture_2d<f32>;\nfn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        );
        let message = wrong_entry.expect_err("a transition's slot in an effect");
        assert!(message.contains("does not provide"), "{message}");
    }

    /// A format 2 manifest of a package with a `radius` knob from 0 to 300,
    /// drawing `passes` before `effect`.
    fn in_passes(passes: &str) -> Manifest {
        Manifest::parse(&format!(
            "format = 2\n[effect]\nid = \"test.passes\"\nname = \"Passes\"\nkind = \"effect\"\n\
             [[param]]\nkey = \"radius\"\nlabel = \"Radius\"\nmax = 300\ndefault = 10\n\
             [wgsl]\nentry = \"effect.wgsl\"\n{passes}"
        ))
        .expect("a valid manifest")
    }

    const TWO_PASSES: &str = "[[wgsl.pass]]\ntarget = \"across\"\nshrink = [\"radius / 3\", \"1\"]\n\
        [[wgsl.pass]]\ntarget = \"down\"\nshrink = [\"radius / 3\", \"radius / 3\"]\n";

    const THROUGH_BOTH: &str = "struct Params { radius: f32 }\n\
        fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
        fn down(uv: vec2<f32>) -> vec4<f32> { return across_at(uv) * across_texel().x; }\n\
        fn effect(uv: vec2<f32>) -> vec4<f32> { return down_at(uv); }";

    /// Each pass's picture is bound after the layer and read through its
    /// own functions, each pass has an entry point of its own, and the
    /// pass carries the stages with their pictures' shrinks worked out
    /// from the knobs: rounded down to a power of two, at most 64.
    #[test]
    fn a_package_drawn_in_passes_binds_and_sizes_each_picture() {
        let manifest = in_passes(TWO_PASSES);
        let shader = Shader::compile(&manifest, THROUGH_BOTH).expect("compiles");
        for line in [
            "@group(0) @binding(2) var across_picture: texture_2d<f32>;",
            "@group(0) @binding(3) var down_picture: texture_2d<f32>;",
            "fn across_at(uv: vec2<f32>) -> vec4<f32>",
            "fn down_texel() -> vec2<f32>",
            "fn fs_across(in: VsOut)",
            "fn fs_down(in: VsOut)",
            "fn fs_main(in: VsOut)",
        ] {
            assert!(shader.source().contains(line), "no `{line}`");
        }
        let stages = |radius: f64| {
            let values = BTreeMap::from([("radius".to_owned(), radius)]);
            shader
                .pass(&values, &manifest.params, 1.0, None, None)
                .stages
                .iter()
                .map(|stage| (stage.entry.clone(), stage.shrink))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            stages(10.0),
            [
                ("fs_across".to_owned(), [2, 1]),
                ("fs_down".to_owned(), [2, 2])
            ]
        );
        for (radius, shrink) in [(0.0, 1), (5.9, 1), (6.0, 2), (48.0, 16), (300.0, 64)] {
            assert_eq!(stages(radius)[1].1, [shrink, shrink], "radius {radius}");
        }
        assert_eq!(stages(f64::NAN)[1].1, [1, 1], "not a number");

        let single = Shader::compile(
            &in_passes(""),
            "struct Params { radius: f32 }\nfn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        )
        .expect("compiles");
        assert!(
            single
                .pass(&BTreeMap::new(), &[], 1.0, None, None)
                .stages
                .is_empty(),
            "a package drawn in one pass has no stages"
        );
    }

    /// A pass reads only the pictures drawn before it - through a helper as
    /// much as directly - and every picture is read by a pass after it.
    #[test]
    fn a_pass_reads_only_what_was_drawn_before_it() {
        let manifest = in_passes(TWO_PASSES);
        let refused = |body: &str| {
            Shader::compile(
                &manifest,
                &format!("struct Params {{ radius: f32 }}\n{body}"),
            )
            .expect_err("refused")
        };
        let own = refused(
            "fn across(uv: vec2<f32>) -> vec4<f32> { return across_at(uv); }\n\
             fn down(uv: vec2<f32>) -> vec4<f32> { return across_at(uv); }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { return down_at(uv); }",
        );
        assert!(own.contains("`across` reads its own picture"), "{own}");
        let later = refused(
            "fn peek(uv: vec2<f32>) -> vec2<f32> { return down_texel(); }\n\
             fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv + peek(uv)); }\n\
             fn down(uv: vec2<f32>) -> vec4<f32> { return across_at(uv); }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { return down_at(uv); }",
        );
        assert!(
            later.contains("`across` reads `down`, which is drawn after it"),
            "{later}"
        );
        let unread = refused(
            "fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
             fn down(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { return down_at(uv); }",
        );
        assert!(
            unread.contains("`across` draws a picture no pass after it reads"),
            "{unread}"
        );
        let missing = refused(
            "fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { return across_at(uv); }",
        );
        assert!(missing.contains("to draw the pass `down`"), "{missing}");
        let bound = Shader::compile(
            &in_passes("[[wgsl.pass]]\ntarget = \"across\"\n"),
            "struct Params { radius: f32 }\n\
             @group(0) @binding(3) var more: texture_2d<f32>;\n\
             fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { return across_at(uv) + textureSampleLevel(more, source_sampler, uv, 0.0); }",
        )
        .expect_err("a binding past the pictures");
        assert!(bound.contains("@group(0) @binding(3)"), "{bound}");
    }

    /// A shrink is an expression over the package's knobs that comes to a
    /// number at every knob's default and bounds, or the package does not
    /// load.
    #[test]
    fn a_shrink_is_a_number_worked_out_from_the_knobs() {
        let with = |shrink: &str| {
            Shader::compile(
                &in_passes(&format!(
                    "[[wgsl.pass]]\ntarget = \"across\"\nshrink = [\"{shrink}\", \"1\"]\n"
                )),
                "struct Params { radius: f32 }\n\
                 fn across(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }\n\
                 fn effect(uv: vec2<f32>) -> vec4<f32> { return across_at(uv); }",
            )
        };
        with("max(radius / 4, 1)").expect("a knob and numbers");
        let unknown = with("WIDTH / 4").expect_err("the layer's size is not a knob");
        assert!(
            unknown.contains("reads `WIDTH`, which is not a knob"),
            "{unknown}"
        );
        let text = with("fixed(radius, 1)").expect_err("text");
        assert!(text.contains("text where a number was needed"), "{text}");
        let broken = with("radius /").expect_err("half an expression");
        assert!(broken.contains("shrink `radius /`"), "{broken}");
    }

    /// A wheel lays its puck and master into a vec3, and a curve its points
    /// in order into eight vec4s with the slopes that keep it from
    /// overshooting and the count of them; with no points a curve is the
    /// line from black to white.
    #[test]
    fn wheels_and_curves_are_laid_into_the_uniforms() {
        let manifest = Manifest::parse(
            "format = 2\n[effect]\nid = \"test.grade\"\nname = \"Grade\"\nkind = \"effect\"\n\
             [[param]]\nkey = \"lift\"\nlabel = \"Lift\"\ntype = \"wheel\"\nmin = -1\nmax = 1\ndefault = 0.25\n\
             [[param]]\nkey = \"luma\"\nlabel = \"Luma\"\ntype = \"curve\"\n\
             [wgsl]\nentry = \"effect.wgsl\"\nspace = \"display\"\n",
        )
        .expect("a manifest");
        let shader = Shader::compile(
            &manifest,
            "struct Params { lift: vec3<f32>, luma: array<vec4<f32>, 8> }\n\
             fn effect(uv: vec2<f32>) -> vec4<f32> { let c = sample(uv); let l = vec3<f32>(curve_at(params.luma, c.r)); return vec4<f32>(grade_wheels(l, params.lift, vec3<f32>(0.0), vec3<f32>(0.0)), c.a); }",
        )
        .expect("compiles");
        let floats = |bytes: Vec<u8>| -> Vec<f32> {
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect()
        };
        let at_rest = floats(shader.params_bytes(&BTreeMap::new(), &manifest.params));
        assert_eq!(
            &at_rest[..3],
            &[0.0, 0.0, 0.25],
            "the puck in the middle, the master at its default"
        );
        assert_eq!(
            &at_rest[4..12],
            &[0.0, 0.0, 1.0, 2.0, 1.0, 1.0, 1.0, 2.0],
            "the straight line"
        );
        let set: BTreeMap<String, f64> = [
            ("lift.x", 0.5),
            ("lift.y", -0.5),
            ("lift.m", -1.0),
            ("luma.1.x", 1.0),
            ("luma.1.y", 1.0),
            ("luma.0.x", 0.0),
            ("luma.0.y", 0.0),
            ("luma.2.x", 0.5),
            ("luma.2.y", 0.8),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
        let laid = floats(shader.params_bytes(&set, &manifest.params));
        assert_eq!(&laid[..3], &[0.5, -0.5, -1.0]);
        let points: Vec<[f32; 4]> = laid[4..16]
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2], p[3]])
            .collect();
        assert_eq!(
            points
                .iter()
                .map(|p| (p[0], p[1], p[3]))
                .collect::<Vec<_>>(),
            [(0.0, 0.0, 3.0), (0.5, 0.8, 3.0), (1.0, 1.0, 3.0)]
        );
        assert!(
            points.iter().all(|p| p[2] >= 0.0),
            "a climbing curve climbs everywhere: {points:?}"
        );
    }

    /// The slopes never let a curve overshoot its points: flat at a peak,
    /// and never steeper than three times a segment's own slope.
    #[test]
    fn a_curve_is_monotone_between_its_points() {
        let peak = monotone_slopes(&[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
        assert_eq!(peak[1], 0.0, "flat at the top");
        let steep = monotone_slopes(&[(0.0, 0.0), (0.1, 0.9), (0.2, 0.95), (1.0, 1.0)]);
        for (k, pair) in [(0.0, 0.0), (0.1, 0.9), (0.2, 0.95), (1.0, 1.0)]
            .windows(2)
            .enumerate()
        {
            let secant = (pair[1].1 - pair[0].1) / (pair[1].0 - pair[0].0);
            assert!(
                steep[k] <= 3.0 * secant + 1e-9 && steep[k + 1] <= 3.0 * secant + 1e-9,
                "{steep:?}"
            );
        }
        let values = |pairs: &[(&str, f64)]| -> BTreeMap<String, f64> {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect()
        };
        let bend = [(0.0, 0.0), (0.5, 0.6), (1.0, 1.0)];
        let slopes = monotone_slopes(&bend);
        assert!((curve_value(&bend, &slopes, 0.25) - 0.3125).abs() < 1e-9);
        assert_eq!(curve_value(&bend, &slopes, 1.5), 1.5, "past white carried");
        assert_eq!(
            curve_value(&bend, &slopes, -0.2),
            -0.2,
            "below black carried"
        );
        assert_eq!(
            curve_points(&values(&[("c.0.x", 0.3), ("c.0.y", 0.7)]), "c"),
            [(0.0, 0.0), (1.0, 1.0)],
            "one point is no curve"
        );
        assert_eq!(
            curve_points(
                &values(&[
                    ("c.0.x", 1.5),
                    ("c.0.y", -1.0),
                    ("c.3.x", 0.2),
                    ("c.3.y", 0.4),
                    ("c.5.x", 0.2),
                    ("c.5.y", 0.6)
                ]),
                "c"
            ),
            [(0.2, 0.6), (1.0, 0.0)],
            "held to the square, in order, one point to a place"
        );
    }

    /// The pipeline key follows the source, so a shader edited without a
    /// version bump does not keep a stale pipeline.
    #[test]
    fn the_key_changes_with_the_source() {
        let manifest = Manifest::parse(
            "format = 2\n[effect]\nid = \"test.key\"\nname = \"Key\"\nkind = \"effect\"\n[wgsl]\nentry = \"effect.wgsl\"\n",
        )
        .expect("a manifest");
        let one = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv); }",
        )
        .expect("compiles");
        let two = Shader::compile(
            &manifest,
            "fn effect(uv: vec2<f32>) -> vec4<f32> { return sample(uv) * 0.5; }",
        )
        .expect("compiles");
        assert_ne!(one.key, two.key);
        assert!(one.key.starts_with("test.key@1#"));
    }
