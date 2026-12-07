// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Blending a plan's layers into one frame.
//!
//! The [`Compositor`] trait is what the export and the monitor draw
//! through, and a [`FramePlan`] is all it takes. The wgpu compositor is the
//! one implementation: a machine without a GPU runs it on the platform's
//! software adapter (WARP, lavapipe). The CPU compositor that was the
//! reference lives on in the tests alone ([`crate::reference`]), as the
//! oracle the GPU's plain layers are held to.

use concat_core::frame::Frame;
use concat_core::shader::TransitionPass;
use concat_core::yuv::{Nv12, YuvRange};

use crate::plan::FramePlan;

/// A completed frame returned by the compositor's asynchronous path.
pub enum Drawn {
    /// The rendered picture in its normal RGBA representation.
    Rgba(Frame),
    /// The resolved picture converted to NV12 before GPU readback.
    Nv12(Nv12),
}

/// Draws a plan into a frame.
pub trait Compositor {
    /// Draws `plan`'s layers bottom-most first over an opaque black
    /// background, every treatment applied over the stack beneath its
    /// track.
    ///
    /// Layers may hang off any edge; anything outside the output is clipped.
    /// The result is always fully opaque - it is what goes to screen or to an
    /// encoder, and neither has anything to show through.
    fn render(&mut self, plan: &FramePlan) -> Frame;

    /// Starts a frame without waiting for its readback. Compositors that do
    /// not support pipelining return false and leave the plan untouched.
    fn submit(&mut self, _plan: &FramePlan) -> bool {
        false
    }

    /// Starts an SDR frame and converts the resolved GPU texture to NV12
    /// before readback. Compositors without a compatible compute path return
    /// false so callers can use the ordinary RGBA submission instead.
    fn submit_nv12(&mut self, _plan: &FramePlan, _range: YuvRange) -> bool {
        false
    }

    /// Collects the oldest frame submitted through `submit` or
    /// `submit_nv12`.
    fn collect(&mut self) -> Option<Drawn> {
        None
    }

    /// Combines two finished frames with a transition: the outgoing picture
    /// `from` and the incoming one `to`, at the pass's `progress`. The shader
    /// owns the blend. `None` from a compositor that cannot run it: the
    /// caller then shows the fallback dissolve the incoming layer already
    /// carries.
    fn combine(
        &mut self,
        _width: u32,
        _height: u32,
        _time: f32,
        _from: &Frame,
        _to: &Frame,
        _pass: &TransitionPass,
    ) -> Option<Frame> {
        None
    }

    /// From here on, frames of an HDR plan come back for an HDR file - the
    /// light on Rec. 2020's primaries, encoded HLG or PQ as the plan's
    /// output says, sixteen bits a channel - rather than rolled off into
    /// eight bits for an SDR one. A compositor that cannot does nothing,
    /// and its frames stay SDR.
    fn deliver_hdr(&mut self, _on: bool) {}

    /// Whether the device this draws on has been lost - a reset, a hang, a
    /// driver gone - after which every frame it hands back is black. An
    /// export checks it after each frame and stops with an error rather
    /// than write a file of black.
    fn lost(&self) -> bool {
        false
    }
}
