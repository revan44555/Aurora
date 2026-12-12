//! Monitor preview frame planning and source preparation.
//!
//! The public types and functions are re-exported by the crate root so
//! existing `concat_export::preview_frame` and related paths remain stable.

use super::*;

/// One paused-monitor frame: the same clip list the exporter takes, one
/// timestamp, a preview resolution.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFrameRequest {
    /// The timeline instant to composite, in seconds.
    pub time: f64,
    /// Preview frame width in pixels.
    pub width: u32,
    /// Preview frame height in pixels.
    pub height: u32,
    /// Frame rate numerator - an exact fraction, so 29.97 stays 30000/1001.
    pub rate_num: i64,
    /// Frame rate denominator; see `rate_num`.
    pub rate_den: i64,
    /// The flattened clip list, exactly as an export would take it.
    pub clips: Vec<ExportClip>,
    /// What the timeline is output in; SDR when a request does not say.
    #[serde(default)]
    pub color_space: ColorSpace,
    /// What shows where no picture covers the frame; opaque black when a
    /// request does not say.
    #[serde(
        default = "opaque_black",
        deserialize_with = "concat_project::model::rgba_array"
    )]
    pub canvas: [u8; 4],
}

/// The signal a timeline of `space` is drawn for (`FramePlan::output`).
pub fn output_of(space: ColorSpace) -> Signal {
    match space {
        ColorSpace::Sdr => Signal::Sdr,
        ColorSpace::Hlg => Signal::Hlg,
        ColorSpace::Pq => Signal::Pq,
    }
}

/// Composites the true frame at one instant, for the paused monitor.
///
/// The identical plan/composite the exporter runs, fed from the reader pool
/// so scrubbing revisits are cache hits. Fade-to-colour transitions are NOT
/// baked here - their filter frame numbers assume decode-from-clip-start,
/// which pooled seeks break - so the UI keeps drawing its veil, whose shape
/// already matches the exporter's. Returns raw RGBA, exactly
/// `width * height * 4` bytes.
pub fn preview_frame(
    pool: &concat_media::ReaderPool,
    request: &PreviewFrameRequest,
) -> Result<Vec<u8>, String> {
    let sources = preview_sources(pool, request)?;
    // The window composites on its own device through `preview_sources`;
    // this is the API's and the command line's frame, on the shared
    // headless compositor.
    headless(|gpu| sources.composite(gpu).into_pixels())
}

/// The paused monitor's frame, described but not yet drawn: the plan
/// with every picture decoded and placed, so a caller with a GPU can draw
/// it where it is shown.
pub struct PreviewSources {
    plan: FramePlan,
    treatments: Vec<Treatment>,
    transitions: Vec<TransitionSpan>,
}

impl PreviewSources {
    /// The frame's description, with every treatment that is shaders
    /// alone already in it; a compositor draws this and nothing else. A
    /// treatment that needs FFmpeg is not in it: see
    /// [`PreviewSources::needs_cpu`].
    pub fn plan(&self) -> &FramePlan {
        &self.plan
    }

    /// Whether the frame cannot be drawn from [`PreviewSources::plan`]
    /// alone, and can only be drawn whole through
    /// [`PreviewSources::composite`]: a live transition is a two-input
    /// combine a plain `FramePlan` has no way to describe.
    pub fn needs_cpu(&self) -> bool {
        self.transitions
            .iter()
            .any(|span| span.covers(self.plan.time))
    }

    /// The instant, in seconds.
    pub fn seconds(&self) -> f32 {
        self.plan.seconds()
    }

    /// The frame, treatments and transitions included, drawn with `compositor`.
    pub fn composite(&self, compositor: &mut dyn Compositor) -> Frame {
        composite_treated(compositor, &self.plan, &self.treatments, &self.transitions)
    }

    /// The frame as raw RGBA, drawn on the shared headless compositor: the
    /// monitor's picture where the window has no device of its own.
    pub fn pixels(&self) -> Result<Vec<u8>, String> {
        headless(|gpu| self.composite(gpu).into_pixels())
    }

    /// The frame drawn whole on the GPU and kept there, when what stops
    /// [`PreviewSources::plan`] drawing it alone is a packaged transition
    /// and nothing else: no live treatment, no layer above the incoming
    /// lane. `None` otherwise, or when the shader cannot run; the caller
    /// then takes [`PreviewSources::composite`]. The same pictures and the
    /// same shader as that path, without its three round trips through
    /// memory a frame.
    pub fn transition_texture(
        &self,
        gpu: &mut concat_render::WgpuCompositor,
    ) -> Option<concat_render::wgpu::Texture> {
        let time = self.plan.time;
        if self
            .treatments
            .iter()
            .any(|treatment| treatment.covers(time))
        {
            return None;
        }
        let span = self.transitions.iter().find(|span| span.covers(time))?;
        if self
            .plan
            .layers
            .iter()
            .any(|layer| layer.track > span.to_track)
        {
            return None;
        }
        let pass =
            Catalogue::builtin().transition_pass(&span.id, &span.params, span.progress(time))?;
        let (from, to) = transition_stages(&self.plan, span);
        gpu.render_transition_texture(&from, &to, &pass)
    }
}

/// Decodes the pictures the paused monitor's frame is made of, through the
/// reader pool so scrubbing revisits are cache hits. See [`preview_frame`]
/// for the rules on what counts as a failure.
pub fn preview_sources(
    pool: &concat_media::ReaderPool,
    request: &PreviewFrameRequest,
) -> Result<PreviewSources, String> {
    preview_sources_of(
        pool,
        &preview_timeline(request),
        request.time,
        concat_media::Reading::Original,
        false,
    )
}

/// The size a source picture must cover to be decoded at a level. A
/// paused picture covers exactly its output. A moving one may fall a tenth
/// short: the level it then takes is the one a half-scale picture needs,
/// instead of a full decode for every frame of playback, at the cost of a
/// picture about a tenth larger than its decode, which the compositor
/// draws at playback's size anyway.
fn cover_of(output: (u32, u32), moving: bool) -> (u32, u32) {
    if moving {
        (output.0 * 9 / 10, output.1 * 9 / 10)
    } else {
        output
    }
}

/// The pool's request for one planned layer: the source frame at the
/// level that covers the output, so the cached picture is the file's and
/// no knob invalidates it. `reading` says which copy of the file: a
/// stand-in for a picture that is moving, never for the paused monitor.
/// `moving` is the playing picture, which may decode a level coarser; see
/// [`cover_of`].
fn frame_request(
    plan: &PreviewPlan,
    layer: &concat_render::PlannedLayer,
    (width, height): (u32, u32),
    still: bool,
    reading: concat_media::Reading,
    moving: bool,
) -> concat_media::FrameRequest {
    let (cover_width, cover_height) =
        cover_of((plan.width.max(width), plan.height.max(height)), moving);
    concat_media::FrameRequest::new(&layer.media, layer.source_time, width, height)
        .covering(cover_width, cover_height)
        .as_still(still)
        .reading(reading)
        .in_range(plan.built.ranges.get(&layer.clip).copied())
        // The compositor fits the picture into its place, so an untreated
        // frame is drawn at the level it was decoded at - deep, for an HDR
        // clip, unless a cutout has to cut it in eight bits.
        .at_any_size(true)
        .deep_when_untreated(!plan.built.cutouts.contains_key(&layer.clip))
}

/// [`preview_sources`] for one instant of a plan already built, each file
/// read from the copy `reading` names where it has one.
pub fn preview_sources_of(
    pool: &concat_media::ReaderPool,
    plan: &PreviewPlan,
    seconds: f64,
    reading: concat_media::Reading,
    moving: bool,
) -> Result<PreviewSources, String> {
    let rate = plan.rate;
    let BuiltTimeline {
        timeline,
        stills,
        decode_sizes,
        tracks,
        treatments,
        transitions,
        geometry,
        shapes,
        ranges: _,
        chains,
        reveal_maps,
        cutouts,
        stabilized,
        highlight,
        backdrops,
    } = &plan.built;
    let highlight = *highlight;
    let time = quantise(seconds, rate);
    let plan_at = plan_frame(timeline, time);

    let mut layers: Vec<PlannedLayer> = Vec::with_capacity(plan_at.layers.len());
    let mut failures: Vec<String> = Vec::new();
    for layer in &plan_at.layers {
        let (decode_width, decode_height) = decode_sizes
            .get(&layer.clip)
            .copied()
            .unwrap_or((plan.width, plan.height));
        // A source that fails to decode contributes nothing rather than
        // blanking the monitor - same grace the exporter extends.
        match pool.frame(&frame_request(
            plan,
            layer,
            (decode_width, decode_height),
            stills.contains(&layer.clip),
            reading,
            moving,
        )) {
            Ok(frame) => {
                let highlighted = highlight == Some(layer.clip);
                let frame = match cutouts.get(&layer.clip).and_then(|job| {
                    if highlighted {
                        job.highlight(&frame, layer.source_time)
                    } else {
                        job.cut(&frame, layer.source_time)
                    }
                }) {
                    Some(drawn) => std::sync::Arc::new(drawn),
                    None => frame,
                };
                layers.push(filled(
                    layer,
                    frame,
                    tracks.get(&layer.clip).copied().unwrap_or(0),
                    passes_at(chains, reveal_maps, timeline, layer.clip, time),
                    geometry.get(&layer.clip),
                    shapes_at(shapes, layer, time, rate),
                    stabilized.get(&layer.clip),
                ))
            }
            Err(error) => failures.push(format!("{}: {error}", layer.media.display())),
        }
    }

    // Planned layers with nothing decoded is a failed preview, not a black
    // frame: compositing zero sources yields opaque black, and the caller
    // would draw that "truth" over its own perfectly good approximation. An
    // *empty plan* still composites - a gap in the timeline really is black.
    if layers.is_empty() && !plan_at.layers.is_empty() {
        return Err(format!(
            "no layer decoded for the paused preview: {}",
            failures.join(" / ")
        ));
    }

    let mut frame_plan = FramePlan {
        time,
        width: plan.width,
        height: plan.height,
        canvas: plan_at.canvas,
        layers: with_backdrops(
            layers,
            backdrops,
            |clip| !stills.contains(&clip) && !cutouts.contains_key(&clip),
            pool,
            (plan.width, plan.height),
        ),
        treatments: Vec::new(),
        output: plan.output,
    };
    // Every live treatment goes into the plan now, so a caller drawing the
    // plan itself has them.
    frame_plan.treatments = treatments
        .iter()
        .filter(|treatment| treatment.covers(time))
        .map(|treatment| PlannedTreatment {
            track: treatment.track,
            effects: treatment.passes_at(time),
            strength: treatment.strength_at(time),
            clip_start: treatment.start.as_f64() as f32,
            clip_length: (treatment.end - treatment.start).as_f64() as f32,
        })
        .collect();
    frame_plan
        .treatments
        .sort_by_key(|treatment| treatment.track);
    Ok(PreviewSources {
        plan: frame_plan,
        treatments: treatments.clone(),
        transitions: transitions.clone(),
    })
}

/// The preview's timeline, built the exporter's way and kept: everything
/// about a clip list that does not depend on the instant, so a caller
/// showing many instants of one document builds it once. See
/// [`preview_plan`].
pub struct PreviewPlan {
    built: BuiltTimeline,
    rate: FrameRate,
    width: u32,
    height: u32,
    /// What the timeline is output in.
    output: Signal,
}

/// Builds the plan for `clips` at one output size and rate. The costly
/// half of a preview - transitions resolved, the engine timeline, every
/// chain and pass, every cutout's masks found on disk - and the half that
/// only changes when the document does.
pub fn preview_plan(
    clips: &[ExportClip],
    width: u32,
    height: u32,
    rate_num: i64,
    rate_den: i64,
    color_space: ColorSpace,
    canvas: [u8; 4],
) -> PreviewPlan {
    // A preview has no error to give, and a picture at the wrong pace beats
    // none; the document opens with a sane rate (VideoSettings::or) anyway.
    let rate = FrameRate::checked(rate_num, rate_den).unwrap_or(FrameRate::THIRTY);
    let mut resolved = clips.to_vec();
    let transitions = resolve_transitions(&mut resolved, rate);
    let visible: Vec<&ExportClip> = resolved
        .iter()
        .filter(|clip| (clip.kind.is_visual() || clip.kind == ClipKind::Layer) && !clip.hidden)
        .collect();

    // build_timeline reads only the output format off the request; the shim
    // keeps one conversion path rather than a preview-flavoured copy of it.
    let shim = ExportRequest {
        output: String::new(),
        width,
        height,
        rate_num,
        rate_den,
        crf: 18,
        preset: String::new(),
        codec: VideoCodec::H264,
        ten_bit: false,
        rate_mode: RateMode::Vbr,
        bitrate_kbps: 0,
        color_range: concat_media::ColorRange::Limited,
        color_space,
        hdr: false,
        effect_time_offset: 0.0,
        canvas,
        clips: Vec::new(),
    };
    PreviewPlan {
        built: build_timeline(&shim, rate, &visible, transitions),
        rate,
        width,
        height,
        output: output_of(color_space),
    }
}

/// The plan a request describes; see [`preview_plan`].
fn preview_timeline(request: &PreviewFrameRequest) -> PreviewPlan {
    preview_plan(
        &request.clips,
        request.width,
        request.height,
        request.rate_num,
        request.rate_den,
        request.color_space,
        request.canvas,
    )
}

/// Warms the reader pool for the frames about to be presented.
///
/// The playback stream's decode-ahead half: while the UI presents the frame
/// at `request.time`, this decodes the next `frames` frame instants into the
/// pool's cache so the next pulls are hits, not decode waits. Requests stay
/// monotonic and one frame apart, which is exactly what keeps the pool's
/// readers rolling forward instead of respawning FFmpeg to seek.
///
/// Compositing is skipped - the pull composites - and so are failures: a
/// source that will not decode fails the pull too, and that is the path
/// with an error channel.
pub fn preview_prefetch(
    pool: &concat_media::ReaderPool,
    request: &PreviewFrameRequest,
    frames: u32,
) {
    preview_prefetch_of(pool, &preview_timeline(request), request.time, frames);
}

/// [`preview_prefetch`] from a plan already built: every frame of the
/// next `frames` instants pulled through the pool, here and now.
pub fn preview_prefetch_of(
    pool: &concat_media::ReaderPool,
    plan: &PreviewPlan,
    seconds: f64,
    frames: u32,
) {
    for moment in preview_moments(
        plan,
        seconds,
        frames,
        concat_media::Reading::Original,
        false,
    ) {
        for request in &moment.frames {
            let _ = pool.frame(request);
        }
    }
}

/// The instants after `seconds` and the frames each is made of, as a
/// prefetcher takes them: the next `frames` output instants of `plan`,
/// nearest first, with every visible layer's request at each. Nothing is
/// decoded here; see `concat_media::Prefetcher::advance`.
pub fn preview_moments(
    plan: &PreviewPlan,
    seconds: f64,
    frames: u32,
    reading: concat_media::Reading,
    moving: bool,
) -> Vec<concat_media::Moment> {
    let rate = plan.rate;
    let BuiltTimeline {
        timeline,
        stills,
        decode_sizes,
        ..
    } = &plan.built;
    let fps = rate.fps().as_f64();
    (1..=frames)
        .map(|ahead| {
            let time = seconds + f64::from(ahead) / fps;
            let plan_at = plan_frame(timeline, quantise(time, rate));
            concat_media::Moment {
                time,
                frames: plan_at
                    .layers
                    .iter()
                    .map(|layer| {
                        let size = decode_sizes
                            .get(&layer.clip)
                            .copied()
                            .unwrap_or((plan.width, plan.height));
                        frame_request(
                            plan,
                            layer,
                            size,
                            stills.contains(&layer.clip),
                            reading,
                            moving,
                        )
                    })
                    .collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::cover_of;

    #[test]
    fn a_paused_picture_covers_its_output_and_a_moving_one_a_tenth_less() {
        assert_eq!(cover_of((396, 528), false), (396, 528));
        assert_eq!(cover_of((396, 528), true), (356, 475));
    }
}
