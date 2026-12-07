// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The edit itself, owned by the engine.
//!
//! The model ([`model`]), every operation as a serialisable
//! [`commands::Command`], the tolerant document reader and compatible writer
//! ([`doc`]), and the undo stack ([`editor::Editor`]) - all headless, all
//! testable without a window.
//!
//! Two rules hold throughout:
//!
//! 1. **The document format is frozen by the documents that exist.** Saved
//!    projects load forever, tolerance rules included, because users' work
//!    does not migrate on our schedule. Format changes go through
//!    `DOCUMENT_VERSION`.
//! 2. **f64 seconds and String ids are the document's terms**, kept until a
//!    version 2 decides otherwise on purpose.
//!
//! Deliberately a separate crate rather than part of `concat-core`: the
//! document model needs serde, and concat-core's zero-dependency rule is worth
//! more than the adjacency.

pub mod commands;
pub mod doc;
pub mod editor;
pub mod model;
pub mod placement;
pub mod runs;
pub mod speed;
pub mod srt;

pub use commands::{
    Command, CommandError, Outcome, PlayheadSide, consolidation_clips, delete_to_playhead,
    why_not_merge,
};
pub use doc::{DOCUMENT_VERSION, DocumentSettings, document_version, from_document, to_document};
pub use editor::{Editor, RetiredFields};
pub use model::Project;

#[cfg(test)]
mod tests;
