// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! CPU-only reference model for the Android hardware-buffer frame lease.
//!
//! This is deliberately test-only until the ImageReader producer and Vulkan
//! submission owner are implemented. Production code must enforce the same
//! rule: once GPU work has been submitted, the producer image cannot be
//! released until completion has been observed.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeaseState {
    /// An ImageReader Image (and its HardwareBuffer) is held by the frame owner.
    Acquired,
    /// Vulkan successfully imported the buffer; the frame owner still holds it.
    Imported,
    /// At least one submitted GPU operation may still reference the image.
    InFlight,
    /// All GPU operations referencing the image have completed.
    GpuComplete,
    /// The producer Image lease may now be closed/requeued.
    Released,
}

impl LeaseState {
    fn transition(self, next: Self) -> Option<Self> {
        let valid = matches!(
            (self, next),
            (Self::Acquired, Self::Imported)
                | (Self::Acquired, Self::Released)
                | (Self::Imported, Self::InFlight)
                | (Self::Imported, Self::Released)
                | (Self::InFlight, Self::GpuComplete)
                | (Self::GpuComplete, Self::Released)
        );
        valid.then_some(next)
    }
}

/// CPU-only reference model for FFmpeg's MediaCodec helper ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperState {
    /// Allocated, but not attached to AVCodecContext by successful init.
    Allocated,
    /// Successfully initialized and attached to AVCodecContext.
    Initialized,
    /// The matching deallocator has already been selected and applied.
    Freed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperCleanup {
    /// Failed initialization left an unattached allocation.
    FreeUnattachedAllocation,
    /// Successful initialization attached the helper to AVCodecContext.
    FreeInitializedHelper,
    /// Cleanup was already performed; never deallocate twice.
    AlreadyFreed,
}

impl HelperState {
    fn initialized(self) -> Option<Self> {
        matches!(self, Self::Allocated).then_some(Self::Initialized)
    }

    fn cleanup(self) -> (Self, HelperCleanup) {
        let action = match self {
            Self::Allocated => HelperCleanup::FreeUnattachedAllocation,
            Self::Initialized => HelperCleanup::FreeInitializedHelper,
            Self::Freed => HelperCleanup::AlreadyFreed,
        };
        (Self::Freed, action)
    }
}

/// Monotonic identity for one decoder/surface session. A seek, flush, or
/// software fallback advances the generation so delayed producer callbacks
/// from the previous session cannot be paired with newly decoded frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DecoderGeneration(u64);

/// CPU-only reference gate for rejecting stale ImageReader callbacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GenerationGate {
    current: u64,
    exhausted: bool,
}

impl GenerationGate {
    fn current(self) -> DecoderGeneration {
        DecoderGeneration(self.current)
    }

    fn advance(&mut self) -> Option<DecoderGeneration> {
        let Some(next) = self.current.checked_add(1) else {
            self.exhausted = true;
            return None;
        };
        self.current = next;
        Some(self.current())
    }

    fn accepts(self, generation: DecoderGeneration) -> bool {
        !self.exhausted && generation == self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::{GenerationGate, HelperCleanup, HelperState, LeaseState};

    #[test]
    fn successful_helper_initialization_uses_matching_cleanup() {
        let initialized = HelperState::Allocated
            .initialized()
            .expect("allocated helper can initialize");
        assert_eq!(initialized, HelperState::Initialized);
        assert_eq!(
            initialized.cleanup(),
            (
                HelperState::Freed,
                HelperCleanup::FreeInitializedHelper
            )
        );
    }

    #[test]
    fn failed_helper_initialization_frees_unattached_allocation() {
        assert_eq!(
            HelperState::Allocated.cleanup(),
            (
                HelperState::Freed,
                HelperCleanup::FreeUnattachedAllocation
            )
        );
    }

    #[test]
    fn helper_cleanup_is_idempotent_and_cannot_initialize_twice() {
        let freed = HelperState::Freed;
        assert_eq!(freed.initialized(), None);
        assert_eq!(
            freed.cleanup(),
            (HelperState::Freed, HelperCleanup::AlreadyFreed)
        );
    }

    #[test]
    fn current_generation_accepts_its_own_callbacks() {
        let gate = GenerationGate::default();
        assert!(gate.accepts(gate.current()));
    }

    #[test]
    fn advancing_generation_rejects_callbacks_from_previous_session() {
        let mut gate = GenerationGate::default();
        let previous = gate.current();
        let current = gate.advance().expect("advance generation");

        assert!(!gate.accepts(previous));
        assert!(gate.accepts(current));
    }

    #[test]
    fn multiple_resets_reject_every_older_generation() {
        let mut gate = GenerationGate::default();
        let first = gate.current();
        let second = gate.advance().expect("second generation");
        let third = gate.advance().expect("third generation");

        assert!(!gate.accepts(first));
        assert!(!gate.accepts(second));
        assert!(gate.accepts(third));
    }

    #[test]
    fn generation_overflow_fails_closed() {
        let mut gate = GenerationGate {
            current: u64::MAX,
            exhausted: false,
        };
        let last = gate.current();

        assert_eq!(gate.advance(), None);
        assert!(!gate.accepts(last));
    }

    #[test]
    fn lease_transition_matrix_rejects_every_undeclared_edge() {
        let states = [
            LeaseState::Acquired,
            LeaseState::Imported,
            LeaseState::InFlight,
            LeaseState::GpuComplete,
            LeaseState::Released,
        ];
        let valid = [
            (LeaseState::Acquired, LeaseState::Imported),
            (LeaseState::Acquired, LeaseState::Released),
            (LeaseState::Imported, LeaseState::InFlight),
            (LeaseState::Imported, LeaseState::Released),
            (LeaseState::InFlight, LeaseState::GpuComplete),
            (LeaseState::GpuComplete, LeaseState::Released),
        ];

        for from in states {
            for to in states {
                let expected = valid.contains(&(from, to)).then_some(to);
                assert_eq!(
                    from.transition(to),
                    expected,
                    "unexpected lease transition: {from:?} -> {to:?}"
                );
            }
        }
    }

    #[test]
    fn normal_frame_lease_releases_only_after_gpu_completion() {
        let state = LeaseState::Acquired
            .transition(LeaseState::Imported)
            .expect("import");
        let state = state.transition(LeaseState::InFlight).expect("submit");
        let state = state
            .transition(LeaseState::GpuComplete)
            .expect("GPU completion");
        assert_eq!(
            state.transition(LeaseState::Released),
            Some(LeaseState::Released)
        );
    }

    #[test]
    fn acquired_image_can_be_released_when_import_fails() {
        assert_eq!(
            LeaseState::Acquired.transition(LeaseState::Released),
            Some(LeaseState::Released)
        );
    }

    #[test]
    fn imported_image_can_be_released_when_submission_never_occurs() {
        assert_eq!(
            LeaseState::Imported.transition(LeaseState::Released),
            Some(LeaseState::Released)
        );
    }

    #[test]
    fn in_flight_image_cannot_be_released_before_gpu_completion() {
        assert_eq!(
            LeaseState::InFlight.transition(LeaseState::Released),
            None
        );
    }

    #[test]
    fn image_cannot_skip_import_or_completion() {
        assert_eq!(LeaseState::Acquired.transition(LeaseState::InFlight), None);
        assert_eq!(
            LeaseState::InFlight.transition(LeaseState::Released),
            None
        );
    }

    #[test]
    fn released_image_cannot_be_reused_as_the_same_lease() {
        assert_eq!(
            LeaseState::Released.transition(LeaseState::Acquired),
            None
        );
    }
}
