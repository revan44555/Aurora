// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Generic byte-budgeted LRU for decoded frame data.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use concat_core::frame::Frame;

/// A byte-budgeted LRU of decoded frames.
///
/// Plain and measurable on purpose: a `HashMap` plus a logical clock, evicting
/// the least-recently-touched frame until the budget holds. At preview sizes a
/// frame is ~2-4 MB, so the default budget holds a few hundred frames - many
/// seconds of scrub history.
pub struct FrameCache<K> {
    pub(super) budget: usize,
    held: usize,
    tick: u64,
    frames: HashMap<K, (Arc<Frame>, u64)>,
}

impl<K: Hash + Eq + Clone> FrameCache<K> {
    /// An empty cache holding at most `budget` bytes of frames.
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            held: 0,
            tick: 0,
            frames: HashMap::new(),
        }
    }

    pub(super) fn get(&mut self, key: &K) -> Option<Arc<Frame>> {
        self.tick += 1;
        let tick = self.tick;
        self.frames.get_mut(key).map(|(frame, touched)| {
            *touched = tick;
            Arc::clone(frame)
        })
    }

    pub(super) fn insert(&mut self, key: K, frame: Arc<Frame>) -> u64 {
        let bytes = frame.pixels().len();
        // Replacement invalidates the old value even when the new frame cannot
        // be cached. Otherwise callers can observe stale pixels and held() lies.
        if let Some((previous, _)) = self.frames.remove(&key) {
            self.held -= previous.pixels().len();
        }
        // A frame larger than the whole budget would evict everything and
        // still not fit; hold it once without caching it.
        if bytes > self.budget {
            return 0;
        }
        self.tick += 1;
        self.frames.insert(key, (frame, self.tick));
        self.held += bytes;
        let mut evicted = 0;
        while self.held > self.budget {
            let Some(oldest) = self
                .frames
                .iter()
                .min_by_key(|(_, (_, touched))| *touched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((frame, _)) = self.frames.remove(&oldest) {
                self.held -= frame.pixels().len();
                evicted += 1;
            }
        }
        evicted
    }

    /// Drops every frame `doomed` says to.
    pub(super) fn drop_where(&mut self, doomed: impl Fn(&K) -> bool) {
        let gone: Vec<K> = self
            .frames
            .keys()
            .filter(|key| doomed(key))
            .cloned()
            .collect();
        for key in gone {
            if let Some((frame, _)) = self.frames.remove(&key) {
                self.held -= frame.pixels().len();
            }
        }
    }

    /// Bytes this cache is allowed to hold.
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Bytes of frames held.
    pub fn held(&self) -> usize {
        self.held
    }

    /// Frames currently held.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// True when nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

