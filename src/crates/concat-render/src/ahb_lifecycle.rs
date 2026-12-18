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

#[cfg(test)]
mod tests {
    use super::LeaseState;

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
