// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The reader pool and frame cache: random access to any frame of any file.
//!
//! A decoder on its own reads *forward*: open it, pull frames in order,
//! drop it. That is exactly right for export and exactly wrong for
//! interactive use, where scrubbing asks for arbitrary (media, time) pairs.
//! This module is the answer:
//!
//! - **Up to three readers per (file, level)**, kept warm between
//!   requests. A request goes to the reader it is just ahead of and rolls
//!   forward (cheap, exact); a request near none of them gets a reader of
//!   its own, or, with three open, seeks the coldest - frame-accurately,
//!   guided by the real timestamps the linked decoder reports. Two places
//!   in one file read in step - a transition between two cuts of the same
//!   shot - each keep a reader, rather than seeking one back and forth a
//!   GOP at a time.
//! - **A byte-budgeted LRU of source frames** in front of the readers,
//!   keyed by the file, the level it was decoded at and the frame index -
//!   and nothing else. A source frame is the picture as the file holds
//!   it, turned the right way up, brought into BT.709 and scaled to a
//!   level: the file's own size halved as many times as still covers what
//!   was asked for. The crop and the effect chain are not in the key. They
//!   are applied to the cached picture on the way out, and their results
//!   kept in a second, smaller cache, so turning an effect knob costs a
//!   filter per frame and not a decode per frame, and scrubbing back over
//!   ground already covered costs a hash lookup whatever the knobs say.
//! - **Proxies.** A file can be given a stand-in - a smaller copy of
//!   itself - and a request that says so reads that instead, under its own
//!   key. Playback reads the proxy; the paused monitor reads the original.
//!
//! Frames roll into the cache as decoding passes them, so rolling forward
//! to frame N caches N-1 frames of the path there.
//!
//! Export decodes every frame exactly once in order and does not come
//! here, with one exception: a clip that runs backwards or on a speed
//! curve cannot be followed by a paced decoder, and each of its frames is
//! sought through [`ReaderPool::frame_at`], which bakes the chain into the
//! decoder the way the paced decoders beside it do. The two paths of one
//! export then agree to the pixel.

mod cache;
pub use cache::FrameCache;

mod reader;
use reader::{MediaFacts, Reader};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use concat_core::frame::Frame;
use concat_core::time::{FrameRate, Rational};

use crate::decode::ColorRange;
use crate::error::Result;
use crate::probe;

/// How far ahead of a reader's position a request may be and still be worth
/// decoding forward to, rather than seeking. Two seconds of 30fps material is
/// sixty decodes - comparable to a seek, and exact.
const ROLL_FORWARD_FRAMES: i64 = 60;

/// Warm readers one file at one level may hold: enough for the two sides of
/// a transition within a file and a scrub elsewhere in it, few enough that
/// a 4K file does not hold a decoder per playback worker.
const READERS_PER_KEY: usize = 3;

/// What one frame request asks for; see [`ReaderPool::frame`].
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FrameRequest {
    /// The media file.
    pub path: PathBuf,
    /// The instant, in the media's own clock.
    pub time: Rational,
    /// The size the whole picture would have at the scale asked for, crop
    /// or no crop: what picks the level the source is decoded at. A clip
    /// cropped to its middle half and fitted to 960 across needs the whole
    /// picture at 1920, and this is where a caller says so.
    pub cover: (u32, u32),
    /// The size the frame comes out at.
    pub size: (u32, u32),
    /// An image file: one frame, served for every time, which the caller
    /// knows from its own model and the pool must not guess from probing.
    pub still: bool,
    /// The chain run in the picture's own pixels before the fit: the crop.
    pub pre: Option<String>,
    /// The effect chain, run at the output size after the fit.
    pub chain: Option<String>,
    /// Read the file's proxy where it has one; see
    /// [`ReaderPool::adopt_proxy`].
    pub proxy: bool,
    /// Read the file's scrub copy where it has one, else its proxy, else
    /// the file: for a playhead being dragged. See
    /// [`ReaderPool::adopt_scrub`].
    pub scrub: bool,
    /// The levels the file is read as, over its own tag; `None` reads the
    /// tag. See [`DecodeOptions::color_range`]. Never applied to a proxy:
    /// a proxy was written from the corrected picture and tagged true.
    pub range: Option<ColorRange>,
    /// The caller draws the frame at whatever size it comes: with no `pre`
    /// and no `chain`, the source frame at its level is served as it is,
    /// rather than fitted to `size` first. The compositor fits a picture of
    /// any size into its place, so for it the fit here is a second scale
    /// and a second cache entry per size; the level is never smaller than
    /// `cover`, so nothing is lost. See [`FrameRequest::at_any_size`].
    pub any_size: bool,
    /// Served deep where the source is wide and nothing treats it here:
    /// its own signal at sixteen bits a channel, for a caller whose frames
    /// go straight to the GPU. Only with `any_size`, since a fit here is
    /// FFmpeg on eight bits. See [`crate::decode::DecodeOptions::deep`].
    pub deep: bool,
}

impl FrameRequest {
    /// A plain request: the frame of `path` at `time`, `width` by `height`,
    /// no crop, no chain, the original file.
    pub fn new(path: impl Into<PathBuf>, time: Rational, width: u32, height: u32) -> Self {
        Self {
            path: path.into(),
            time,
            cover: (width, height),
            size: (width, height),
            still: false,
            pre: None,
            chain: None,
            proxy: false,
            scrub: false,
            range: None,
            any_size: false,
            deep: false,
        }
    }

    /// Reads the file as `range`, whatever it says. See
    /// [`FrameRequest::range`].
    pub fn in_range(mut self, range: Option<ColorRange>) -> Self {
        self.range = range;
        self
    }

    /// Marks the file an image. See [`FrameRequest::still`].
    pub fn as_still(mut self, still: bool) -> Self {
        self.still = still;
        self
    }

    /// Sets the size the whole picture has at this scale. See
    /// [`FrameRequest::cover`].
    pub fn covering(mut self, width: u32, height: u32) -> Self {
        self.cover = (width, height);
        self
    }

    /// Applies `pre` before the fit; empty for none.
    pub fn prefiltered(mut self, pre: Option<&str>) -> Self {
        self.pre = pre
            .filter(|chain| !chain.trim().is_empty())
            .map(str::to_owned);
        self
    }

    /// Applies `chain` after the fit; empty for none.
    pub fn filtered(mut self, chain: Option<&str>) -> Self {
        self.chain = chain
            .filter(|chain| !chain.trim().is_empty())
            .map(str::to_owned);
        self
    }

    /// Served at the source's level when nothing treats the picture; see
    /// [`FrameRequest::any_size`].
    pub fn at_any_size(mut self, any_size: bool) -> Self {
        self.any_size = any_size;
        self
    }

    /// Served deep where it can be; see [`FrameRequest::deep`].
    pub fn deep_when_untreated(mut self, deep: bool) -> Self {
        self.deep = deep;
        self
    }

    /// Reads the proxy where there is one. See [`FrameRequest::proxy`].
    pub fn from_proxy(mut self, proxy: bool) -> Self {
        self.proxy = proxy;
        self
    }

    /// Reads the scrub copy where there is one. See
    /// [`FrameRequest::scrub`].
    pub fn for_scrub(mut self, scrub: bool) -> Self {
        self.scrub = scrub;
        self
    }

    /// Reads the copy `reading` names where the file has one.
    pub fn reading(self, reading: Reading) -> Self {
        self.from_proxy(reading == Reading::Proxy)
            .for_scrub(reading == Reading::Scrub)
    }
}

/// Which copy of a file a frame is read from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Reading {
    /// The file itself: the paused monitor and the export.
    #[default]
    Original,
    /// Its proxy where it has one: a picture that is playing.
    Proxy,
    /// Its scrub copy, else its proxy: a playhead being dragged.
    Scrub,
}

/// A source frame's identity: the file, the level it was decoded at, the
/// frame. The stream is implicit - a file's best video stream is the one
/// every reader opens.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct SourceKey {
    path: PathBuf,
    width: u32,
    height: u32,
    index: i64,
    /// The range the file was read as: the same frame read as full and
    /// as video range is two different pictures.
    range: Option<ColorRange>,
    /// Read deep: a wide source in its own signal, sixteen bits a channel
    /// (see [`DecodeOptions::deep`]) - a different picture from the
    /// tone-mapped eight bits.
    deep: bool,
}

/// A treated frame's identity: the source frame and what was done to it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct TreatedKey {
    source: SourceKey,
    width: u32,
    height: u32,
    pre: Option<String>,
    chain: Option<String>,
    /// Made by a decoder with the chain in its graph rather than from a
    /// cached source frame - export's way, see [`ReaderPool::frame_at`].
    /// The crop then ran in the file's own pixels and not the level's, so
    /// the pictures can differ by a rounding and must not share a key.
    baked: bool,
}

/// How a reader should satisfy a request for `target`, given where it is.
///
/// Pure, so the seek-versus-roll policy is testable without a decoder: the
/// bug this class of code grows is "scrubbing backwards is mysteriously slow",
/// and that is a policy bug, not a decoder bug.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Access {
    /// Decode forward this many frames from the current position.
    Roll(i64),
    /// Jump: the target is behind, or too far ahead to roll to.
    Seek,
}

fn plan_access(current_next: Option<i64>, target: i64) -> Access {
    match current_next {
        Some(next) if target >= next && target - next <= ROLL_FORWARD_FRAMES => {
            Access::Roll(target - next)
        }
        _ => Access::Seek,
    }
}

/// How far a warm reader aimed at `aim` is from serving `target`, or `None`
/// when it would have to seek. Just ahead is a roll. A few frames behind
/// counts too: the prefetch workers decode neighbouring frames at once, so
/// frame k often claims after k+1 has already moved the reader's aim, and
/// treating k as a seek opened a second and a third reader for plain
/// playback of one file.
fn claim_cost(aim: i64, target: i64) -> Option<i64> {
    match plan_access(Some(aim), target) {
        Access::Roll(frames) => Some(frames),
        Access::Seek if target < aim && aim - target <= i64::from(crate::prefetch::AHEAD) => {
            Some(aim - target)
        }
        Access::Seek => None,
    }
}

/// An even size no smaller than two on a side: what the scaler and the
/// codecs are happiest with.
fn even(width: u32, height: u32) -> (u32, u32) {
    ((width & !1).max(2), (height & !1).max(2))
}

/// The level a source of `source` is decoded at to cover `cover`: the
/// source halved as many times as still covers it on both sides. A source
/// no bigger than the cover is decoded at its own size; nothing is ever
/// decoded larger than the file.
fn level_for(source: (u32, u32), cover: (u32, u32)) -> (u32, u32) {
    let (mut width, mut height) = even(source.0, source.1);
    loop {
        let (half_w, half_h) = even(width / 2, height / 2);
        if half_w < cover.0 || half_h < cover.1 || (half_w, half_h) == (width, height) {
            break;
        }
        (width, height) = (half_w, half_h);
    }
    (width, height)
}

/// One reader's identity: the file, the decode size, the baked chains.
type ReaderKey = (
    PathBuf,
    u32,
    u32,
    Option<String>,
    Option<String>,
    Option<ColorRange>,
    bool,
);

/// One warm reader as the pool sees it, without taking the reader's lock.
struct Warm {
    key: ReaderKey,
    reader: Arc<Mutex<Reader>>,
    /// The frame this reader was last handed out for: where it is, or will
    /// be once the caller holding it is done. Requests are routed by this
    /// rather than by the reader's own position, which a decode in flight
    /// holds behind its lock - playback workers asking for neighbouring
    /// frames then queue on the one reader already headed there, as they
    /// always did, instead of each opening another.
    aim: i64,
    /// When it was last asked for; see [`ReaderPool::close_idle`].
    touched: std::time::Instant,
}

/// The warm readers and their recency, behind one short lock. A reader is
/// found here and then used outside this lock, under its own, so a decode
/// on one file never waits on a decode on another.
struct Readers {
    /// Every warm reader, least recently asked for first.
    warm: Vec<Warm>,
    /// Readers kept warm before the least-recently-used is dropped.
    max: usize,
}

impl Readers {
    /// The reader of `key` that `target` is just ahead of - the shortest
    /// roll - or a few frames behind, or, when none is and the key already
    /// holds [`READERS_PER_KEY`], its coldest, which will seek. Made the
    /// most recent and aimed at `target`. `None` means open another.
    fn claim(&mut self, key: &ReaderKey, target: i64) -> Option<Arc<Mutex<Reader>>> {
        let mine = || {
            self.warm
                .iter()
                .enumerate()
                .filter(|(_, warm)| &warm.key == key)
        };
        let near = mine()
            .filter_map(|(at, warm)| Some((claim_cost(warm.aim, target)?, at)))
            .min()
            .map(|(_, at)| at);
        // At the cap the coldest seeks, as the one reader always did: a
        // seek is an open without the open.
        let at = near.or_else(|| {
            (mine().count() >= READERS_PER_KEY)
                .then(|| mine().next())?
                .map(|(at, _)| at)
        })?;
        let mut warm = self.warm.remove(at);
        // A reader claimed from just behind keeps the furthest aim it was
        // given, so the frame racing past it still rolls there.
        warm.aim = if near.is_some() {
            warm.aim.max(target)
        } else {
            target
        };
        warm.touched = std::time::Instant::now();
        let reader = Arc::clone(&warm.reader);
        self.warm.push(warm);
        Some(reader)
    }
}

/// What the pool has done so far: the numbers a scrub benchmark asserts.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CacheStats {
    /// Frames that came out of a decoder.
    pub decoded: u64,
    /// Requests answered from a cached source frame without decoding,
    /// treated on the way out or not.
    pub source_hits: u64,
    /// Requests answered from a cached treated frame: no decode, no filter.
    pub treated_hits: u64,
    /// Source frames put through a crop, a chain or a fit on the way out.
    pub treated: u64,
    /// Requests that did not find a source frame in the cache.
    pub source_misses: u64,
    /// Requests that did not find a treated frame in the cache.
    pub treated_misses: u64,
    /// Frames removed by source-cache LRU eviction.
    pub source_evictions: u64,
    /// Frames removed by treated-cache LRU eviction.
    pub treated_evictions: u64,
    /// Decoder next-frame calls made by the pool.
    pub decode_calls: u64,
    /// Total time spent inside decoder next-frame calls, in nanoseconds.
    pub decode_total_ns: u64,
    /// Seek calls made by the pool.
    pub seek_calls: u64,
    /// Total time spent inside decoder seek calls, in nanoseconds.
    pub seek_total_ns: u64,
}

/// Managed pixel-buffer occupancy and budgets for the source/treated LRUs
/// and held stills. Decoder/native allocations and GPU resources are excluded.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CacheMemory {
    /// Bytes in the source-frame cache.
    pub source_bytes: usize,
    /// Maximum bytes in the source-frame cache.
    pub source_budget: usize,
    /// Bytes in the treated-frame cache.
    pub treated_bytes: usize,
    /// Maximum bytes in the treated-frame cache.
    pub treated_budget: usize,
    /// Bytes in still frames retained outside the LRUs.
    pub still_bytes: usize,
    /// Maximum bytes reserved for retained still frames. A single still
    /// larger than this limit is kept alone to preserve hold_still semantics.
    pub still_budget: usize,
}

impl CacheMemory {
    /// Total bytes currently held by the source and treated frame caches.
    pub fn cached_bytes(self) -> usize {
        self.source_bytes.saturating_add(self.treated_bytes)
    }

    /// Total byte budget across the source and treated frame caches.
    pub fn budget_bytes(self) -> usize {
        self.source_budget.saturating_add(self.treated_budget)
    }

    /// Pixel-buffer bytes managed by the LRUs and retained stills.
    pub fn managed_bytes(self) -> usize {
        self.cached_bytes().saturating_add(self.still_bytes)
    }

    /// Configured byte budget across the LRUs and retained stills.
    pub fn managed_budget_bytes(self) -> usize {
        self.budget_bytes().saturating_add(self.still_budget)
    }
}

impl CacheStats {
    /// What happened between `earlier` and this snapshot.
    pub fn since(self, earlier: CacheStats) -> CacheStats {
        CacheStats {
            decoded: self.decoded - earlier.decoded,
            source_hits: self.source_hits - earlier.source_hits,
            treated_hits: self.treated_hits - earlier.treated_hits,
            treated: self.treated - earlier.treated,
            source_misses: self.source_misses - earlier.source_misses,
            treated_misses: self.treated_misses - earlier.treated_misses,
            source_evictions: self.source_evictions - earlier.source_evictions,
            treated_evictions: self.treated_evictions - earlier.treated_evictions,
            decode_calls: self.decode_calls - earlier.decode_calls,
            decode_total_ns: self.decode_total_ns - earlier.decode_total_ns,
            seek_calls: self.seek_calls - earlier.seek_calls,
            seek_total_ns: self.seek_total_ns - earlier.seek_total_ns,
        }
    }
}

#[derive(Default)]
struct Counters {
    decoded: AtomicU64,
    source_hits: AtomicU64,
    treated_hits: AtomicU64,
    treated: AtomicU64,
    source_misses: AtomicU64,
    treated_misses: AtomicU64,
    source_evictions: AtomicU64,
    treated_evictions: AtomicU64,
    decode_calls: AtomicU64,
    decode_total_ns: AtomicU64,
    seek_calls: AtomicU64,
    seek_total_ns: AtomicU64,
}

/// Random access to frames across many files, cache in front, warm readers
/// behind.
///
/// Shared, not serialised: every method takes `&self`, and the locks inside
/// are held for as little as each step needs. The caches are short locks;
/// each reader is its own, so the playback stream decoding ahead on one
/// file and the monitor pulling a cached frame of another never queue
/// behind each other. Two callers wanting the *same* reader take turns,
/// which is what a single decoder demands anyway.
pub struct ReaderPool {
    /// Source frames: the file at a level, untreated.
    sources: Mutex<FrameCache<SourceKey>>,
    /// Source frames after their crop, fit and chain, at the output size.
    treated: Mutex<FrameCache<TreatedKey>>,
    readers: Mutex<Readers>,
    facts: Mutex<HashMap<PathBuf, Arc<MediaFacts>>>,
    /// Stills that exist nowhere but here: a title painted while its words
    /// are being pulled about, handed in as pixels under a name no file
    /// has, and served from these at whatever size and through whatever
    /// chain a plan asks - see [`ReaderPool::hold_still`]. Retention is
    /// bounded by count and pixel-buffer bytes.
    memory: Mutex<HeldStills>,
    /// The stand-in for each file that has one; see
    /// [`ReaderPool::adopt_proxy`].
    proxies: Mutex<HashMap<PathBuf, PathBuf>>,
    /// The scrub copy for each file that has one; see
    /// [`ReaderPool::adopt_scrub`].
    scrubs: Mutex<HashMap<PathBuf, PathBuf>>,
    counters: Counters,
}

/// Stills retained outside the source/treated LRUs, with a byte budget.
struct HeldStills {
    frames: HashMap<PathBuf, Arc<Frame>>,
    order: std::collections::VecDeque<PathBuf>,
    bytes: usize,
    budget: usize,
}

impl HeldStills {
    fn new(budget: usize) -> Self {
        Self {
            frames: HashMap::new(),
            order: std::collections::VecDeque::new(),
            bytes: 0,
            budget,
        }
    }

    fn insert(&mut self, path: PathBuf, frame: Arc<Frame>) {
        if let Some(previous) = self.frames.insert(path.clone(), Arc::clone(&frame)) {
            self.bytes = self.bytes.saturating_sub(previous.pixels().len());
        }
        self.order.retain(|existing| existing != &path);
        self.order.push_back(path);
        self.bytes = self.bytes.saturating_add(frame.pixels().len());

        // Keep the newest still even when that one frame alone exceeds the
        // budget; otherwise hold_still would silently stop serving it.
        while (self.order.len() > STILLS_HELD || self.bytes > self.budget)
            && self.order.len() > 1
        {
            if let Some(oldest) = self.order.pop_front() {
                if let Some(removed) = self.frames.remove(&oldest) {
                    self.bytes = self.bytes.saturating_sub(removed.pixels().len());
                }
            }
        }
    }

    fn clear(&mut self) {
        self.frames.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// How many in-memory stills the pool keeps, in addition to their byte cap.
const STILLS_HELD: usize = 24;

fn still_frame_budget(cache_bytes: usize) -> usize {
    // Retained stills share the frame-cache budget rather than adding a fixed
    // minimum on small devices. The configured combined budget is at most 9/8
    // of the frame-cache budget; desktop-sized pools retain the 128 MiB cap.
    // A single still larger than this budget remains the documented exception.
    (cache_bytes / 8).min(128 * 1024 * 1024)
}

fn app_memory_class_limit() -> Option<u64> {
    std::env::var("AURORA_APP_MEMORY_LIMIT_BYTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|bytes| *bytes > 0)
}

impl ReaderPool {
    /// A pool with `cache_bytes` of frame cache and up to `max_readers` warm
    /// decoders. A quarter of the budget goes to treated frames, which are
    /// output-sized and few - the frames under and just ahead of the
    /// playhead - and the rest to source frames, which are the scrub
    /// history.
    pub fn new(cache_bytes: usize, max_readers: usize) -> Self {
        let treated = cache_bytes / 4;
        Self {
            sources: Mutex::new(FrameCache::new(cache_bytes - treated)),
            treated: Mutex::new(FrameCache::new(treated)),
            readers: Mutex::new(Readers {
                warm: Vec::new(),
                max: max_readers.max(1),
            }),
            facts: Mutex::new(HashMap::new()),
            memory: Mutex::new(HeldStills::new(still_frame_budget(cache_bytes))),
            proxies: Mutex::new(HashMap::new()),
            scrubs: Mutex::new(HashMap::new()),
            counters: Counters::default(),
        }
    }

    /// 512 MB by default, eight warm readers; Android's app memory class can lower the cache.
    pub fn with_defaults() -> Self {
        Self::new(Self::frame_budget_for(None, app_memory_class_limit()), 8)
    }

    /// The frame cache a machine with `total_memory` bytes of RAM gets: a
    /// sixteenth of it, between 256 MB and 1 GB - 512 MB on an 8 GB
    /// machine, a gigabyte from 16 GB up. A fixed 512 MB was a sixteenth of
    /// a small laptop's memory and a thirtieth of an editing workstation's.
    /// Unknown memory gets the 512 MB the pool always had.
    pub fn frame_budget(total_memory: Option<u64>) -> usize {
        Self::frame_budget_for(total_memory, None)
    }

    /// Bounds the combined frame-cache and retained-still budget by a quarter
    /// of Android's approximate application memory class. Retained stills reserve
    /// one eighth of the frame-cache budget, so the frame cache receives 8/9 of
    /// that combined allowance. No desktop-sized minimum is imposed on phones.
    /// When no app limit is supplied, desktop and existing callers retain the
    /// physical-RAM policy.
    pub fn frame_budget_for(total_memory: Option<u64>, app_memory_limit: Option<u64>) -> usize {
        const MB: u64 = 1024 * 1024;
        let machine_budget = match total_memory {
            Some(total) => (total / 16).clamp(256 * MB, 1024 * MB),
            None => 512 * MB,
        };
        let bytes = app_memory_limit
            .filter(|limit| *limit > 0)
            .map(|limit| {
                let combined_budget = limit / 4;
                // floor(combined_budget * 8 / 9), written without a
                // potentially overflowing multiplication.
                let frame_budget =
                    (combined_budget / 9) * 8 + (combined_budget % 9) * 8 / 9;
                machine_budget.min(frame_budget)
            })
            .unwrap_or(machine_budget);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }

    /// A pool sized for a machine with `total_memory` bytes of RAM; see
    /// [`ReaderPool::frame_budget`]. Eight warm readers at most, and those
    /// not asked for in a while are closed by [`ReaderPool::close_idle`].
    pub fn sized_for(total_memory: Option<u64>) -> Self {
        Self::new(Self::frame_budget(total_memory), 8)
    }

    /// Closes the warm readers nobody has asked for in `idle`, and that no
    /// decode is using now: a decoder holds its own buffers - a 4K one, a
    /// hardware one, a good deal - and eight kept open for files the
    /// playhead left long ago is memory spent on nothing. A reader closed
    /// here is opened again on the next frame wanted from it, at the cost
    /// of one seek. Returns how many went.
    pub fn close_idle(&self, idle: std::time::Duration) -> usize {
        let Ok(mut readers) = self.readers.lock() else {
            return 0;
        };
        let now = std::time::Instant::now();
        let before = readers.warm.len();
        readers.warm.retain(|warm| {
            Arc::strong_count(&warm.reader) > 1 || now.duration_since(warm.touched) < idle
        });
        before - readers.warm.len()
    }

    /// Makes `frame` the still at `path`, a name no file has. The newest
    /// stills are retained up to [`STILLS_HELD`] entries and the pool's
    /// still-byte budget; a single oversized still may be retained alone.
    /// Frames cut from an earlier still of that name are let go.
    pub fn hold_still(&self, path: &Path, frame: Arc<Frame>) {
        if let Ok(mut held) = self.memory.lock() {
            held.insert(path.to_path_buf(), frame);
        }
        self.forget(path);
        if let Ok(mut facts) = self.facts.lock() {
            facts.insert(
                path.to_path_buf(),
                Arc::new(MediaFacts {
                    rate: FrameRate::THIRTY,
                    still: true,
                    frames: None,
                    size: None,
                }),
            );
        }
    }

    /// The still held under `path`, if one is.
    fn held_still(&self, path: &Path) -> Option<Arc<Frame>> {
        self.memory.lock().ok()?.frames.get(path).cloned()
    }

    /// Makes `proxy` the file read for `original` by every request that
    /// asks for a proxy: a smaller copy, the same frames at the same
    /// instants. Cached under its own name, so the original's frames stay.
    pub fn adopt_proxy(&self, original: &Path, proxy: PathBuf) {
        if let Ok(mut proxies) = self.proxies.lock() {
            proxies.insert(original.to_path_buf(), proxy);
        }
    }

    /// The proxy adopted for `original`, if one was.
    pub fn proxy_of(&self, original: &Path) -> Option<PathBuf> {
        self.proxies.lock().ok()?.get(original).cloned()
    }

    /// Makes `scrub` the file read for `original` by every request that is
    /// scrubbing: a small copy whose every frame is a picture of its own,
    /// so any instant is one seek and one decode away. Cached under its
    /// own name, like a proxy.
    pub fn adopt_scrub(&self, original: &Path, scrub: PathBuf) {
        if let Ok(mut scrubs) = self.scrubs.lock() {
            scrubs.insert(original.to_path_buf(), scrub);
        }
    }

    /// The scrub copy adopted for `original`, if one was.
    pub fn scrub_of(&self, original: &Path) -> Option<PathBuf> {
        self.scrubs.lock().ok()?.get(original).cloned()
    }

    /// Drops every cached frame cut from `path` and its probed facts: for
    /// a file that changed on disk.
    pub fn forget(&self, path: &Path) {
        if let Ok(mut sources) = self.sources.lock() {
            sources.drop_where(|key| key.path == path);
        }
        if let Ok(mut treated) = self.treated.lock() {
            treated.drop_where(|key| key.source.path == path);
        }
        if let Ok(mut facts) = self.facts.lock() {
            facts.remove(path);
        }
    }

    /// Approximate pixel-buffer occupancy and byte limits for the frame caches
    /// and retained stills. Shared `Arc<Frame>` allocations can be counted in
    /// more than one cache category; caller-held frames, decoder/native
    /// allocations and GPU resources are not included.
    pub fn cache_memory(&self) -> CacheMemory {
        let (source_bytes, source_budget) = self
            .sources
            .lock()
            .map(|cache| (cache.held(), cache.budget()))
            .unwrap_or_default();
        let (treated_bytes, treated_budget) = self
            .treated
            .lock()
            .map(|cache| (cache.held(), cache.budget()))
            .unwrap_or_default();
        let (still_bytes, still_budget) = self
            .memory
            .lock()
            .map(|stills| (stills.bytes, stills.budget))
            .unwrap_or_default();
        CacheMemory {
            source_bytes,
            source_budget,
            treated_bytes,
            treated_budget,
            still_bytes,
            still_budget,
        }
    }

    /// Bytes held by the source and treated frame caches only. This excludes
    /// held stills and decoder/native or GPU allocations.
    pub fn cached_bytes(&self) -> usize {
        self.cache_memory().cached_bytes()
    }

    /// What the pool has done so far.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            decoded: self.counters.decoded.load(Ordering::Relaxed),
            source_hits: self.counters.source_hits.load(Ordering::Relaxed),
            treated_hits: self.counters.treated_hits.load(Ordering::Relaxed),
            treated: self.counters.treated.load(Ordering::Relaxed),
            source_misses: self.counters.source_misses.load(Ordering::Relaxed),
            treated_misses: self.counters.treated_misses.load(Ordering::Relaxed),
            source_evictions: self.counters.source_evictions.load(Ordering::Relaxed),
            treated_evictions: self.counters.treated_evictions.load(Ordering::Relaxed),
            decode_calls: self.counters.decode_calls.load(Ordering::Relaxed),
            decode_total_ns: self.counters.decode_total_ns.load(Ordering::Relaxed),
            seek_calls: self.counters.seek_calls.load(Ordering::Relaxed),
            seek_total_ns: self.counters.seek_total_ns.load(Ordering::Relaxed),
        }
    }

    fn count(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn cached_source(&self, key: &SourceKey) -> Option<Arc<Frame>> {
        self.sources.lock().ok()?.get(key)
    }

    fn remember_source(&self, key: SourceKey, frame: Arc<Frame>) {
        if let Ok(mut cache) = self.sources.lock() {
            let evicted = cache.insert(key, frame);
            self.counters.source_evictions.fetch_add(evicted, Ordering::Relaxed);
        }
    }

    fn cached_treated(&self, key: &TreatedKey) -> Option<Arc<Frame>> {
        self.treated.lock().ok()?.get(key)
    }

    fn remember_treated(&self, key: TreatedKey, frame: Arc<Frame>) {
        if let Ok(mut cache) = self.treated.lock() {
            let evicted = cache.insert(key, frame);
            self.counters.treated_evictions.fetch_add(evicted, Ordering::Relaxed);
        }
    }

    /// The file a request reads: a scrubbing one its scrub copy, else its
    /// proxy; one that asks for a proxy the proxy; the file itself when
    /// it has neither.
    fn path_for(&self, request: &FrameRequest) -> PathBuf {
        if request.scrub
            && let Some(scrub) = self.scrub_of(&request.path)
        {
            return scrub;
        }
        if (request.proxy || request.scrub)
            && let Some(proxy) = self.proxy_of(&request.path)
        {
            return proxy;
        }
        request.path.clone()
    }

    /// The source frame a request needs and where it sits: the file it
    /// reads, its facts, and the key of the frame at the level that covers
    /// the request.
    fn locate(&self, request: &FrameRequest) -> Result<(Arc<MediaFacts>, SourceKey)> {
        let mut path = self.path_for(request);
        let facts = match self.facts_for(&path, request.still) {
            Ok(facts) => facts,
            // A proxy that cannot be read - the cache cleared under the
            // pool, a folder moved - is forgotten, and the original read
            // instead: a stand-in that has gone is not a missing picture.
            Err(error) if path != request.path => {
                log::warn!(
                    "{}: proxy {} unreadable ({error}); reading the original",
                    request.path.display(),
                    path.display()
                );
                for stand_ins in [&self.proxies, &self.scrubs] {
                    if let Ok(mut stand_ins) = stand_ins.lock()
                        && stand_ins.get(&request.path) == Some(&path)
                    {
                        stand_ins.remove(&request.path);
                    }
                }
                path = request.path.clone();
                self.facts_for(&path, request.still)?
            }
            Err(error) => return Err(error),
        };
        let index = facts.index_at(request.time);
        // A still is cut to the size asked for: one decode, kept, and the
        // levels of a photograph are not worth a photograph's worth of
        // memory each. The size asked for, not the cover: the cover is the
        // frame the picture is placed in, and the decoder's scale is a
        // stretch, so a photograph cut to the cover came out the frame's
        // shape and was drawn across the whole of it (#229). The caller
        // knows the picture's shape from its model and asks for the fitted
        // size; a video's levels keep the source's shape on their own.
        let (width, height) = match facts.size {
            Some(size) if !facts.still => level_for(size, request.cover),
            _ if facts.still => even(request.size.0, request.size.1),
            _ => even(request.cover.0, request.cover.1),
        };
        // A proxy is read as it is tagged: it was written from the
        // corrected picture, so the correction applied twice would undo it.
        let range = (path == request.path).then_some(request.range).flatten();
        // Deep only where the frame is served as it is: a fit or a chain
        // here is FFmpeg, which takes eight bits.
        let deep =
            request.deep && request.any_size && request.pre.is_none() && request.chain.is_none();
        Ok((
            facts,
            SourceKey {
                path,
                width,
                height,
                index,
                range,
                deep,
            },
        ))
    }

    /// The source frame a request needs: the file at the level that covers
    /// it, untreated. What a compositor that applies the crop, the chain
    /// and the placement itself asks for.
    pub fn source(&self, request: &FrameRequest) -> Result<Arc<Frame>> {
        let (facts, key) = self.locate(request)?;
        self.source_frame(&facts, &key)
    }

    /// The frame a request describes: the source frame at its level,
    /// cropped, fitted to the size asked for, and run through the chain.
    /// Cached twice over - the source frame under its own key, the treated
    /// picture under the source's key plus what was done to it - so an
    /// effect edit costs a filter and a scrub over covered ground costs a
    /// lookup. The same `Arc` comes back for the same request while it is
    /// cached, so a compositor that remembers what it uploaded by the
    /// frame's identity uploads it once.
    pub fn frame(&self, request: &FrameRequest) -> Result<Arc<Frame>> {
        let (facts, source_key) = self.locate(request)?;
        let (width, height) = request.size;
        let plain = request.pre.is_none()
            && request.chain.is_none()
            && (request.any_size || (source_key.width, source_key.height) == (width, height));
        if plain {
            return self.source_frame(&facts, &source_key);
        }
        let key = TreatedKey {
            source: source_key,
            width,
            height,
            pre: request.pre.clone(),
            chain: request.chain.clone(),
            baked: false,
        };
        if let Some(frame) = self.cached_treated(&key) {
            Self::count(&self.counters.treated_hits);
            return Ok(frame);
        }
        Self::count(&self.counters.treated_misses);
        let source = self.source_frame(&facts, &key.source)?;
        let treated = Arc::new(crate::treat::fit(
            &source,
            request.pre.as_deref(),
            width,
            height,
            request.chain.as_deref(),
        )?);
        Self::count(&self.counters.treated);
        self.remember_treated(key, Arc::clone(&treated));
        Ok(treated)
    }

    /// The frame of `path` on screen at `time` (in the media's own clock),
    /// scaled to `width` x `height`, with `pre` and `chain` baked into the
    /// decoder's own graph: the crop in the file's pixels, the fit, the
    /// chain at the output size.
    ///
    /// Export's way of reading a frame, and the pixels a paced decoder with
    /// the same options makes. The monitor asks through
    /// [`ReaderPool::frame`] instead, whose cache the chain does not
    /// invalidate. Without a crop or a chain the two are the same request.
    /// `deep` reads a wide source in its own signal where there is no crop
    /// and no chain; see [`DecodeOptions::deep`].
    #[allow(clippy::too_many_arguments)]
    pub fn frame_at(
        &self,
        path: &Path,
        time: Rational,
        width: u32,
        height: u32,
        still: bool,
        chain: Option<&str>,
        pre: Option<&str>,
        range: Option<ColorRange>,
        deep: bool,
    ) -> Result<Arc<Frame>> {
        let chain = chain.filter(|chain| !chain.trim().is_empty());
        let pre = pre.filter(|pre| !pre.trim().is_empty());
        let facts = self.facts_for(path, still)?;
        let index = facts.index_at(time);
        let source_key = SourceKey {
            path: path.to_path_buf(),
            width,
            height,
            index,
            range,
            deep: deep && chain.is_none() && pre.is_none(),
        };
        if chain.is_none() && pre.is_none() {
            return self.source_frame(&facts, &source_key);
        }
        let key = TreatedKey {
            source: source_key,
            width,
            height,
            pre: pre.map(str::to_owned),
            chain: chain.map(str::to_owned),
            baked: true,
        };
        if let Some(frame) = self.cached_treated(&key) {
            Self::count(&self.counters.treated_hits);
            return Ok(frame);
        }
        Self::count(&self.counters.treated_misses);
        // A still held in memory has no file to open: it is cut to the size
        // and through the chain asked for, here, and kept like any frame.
        if let Some(source) = self.held_still(path) {
            let spec: String = [pre, chain]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(",");
            let frame = Arc::new(crate::treat::treat_to(&source, width, height, &spec)?);
            Self::count(&self.counters.treated);
            self.remember_treated(key, Arc::clone(&frame));
            return Ok(frame);
        }
        let shared = self.reader(path, width, height, chain, pre, range, false, &facts, index)?;
        let mut reader = shared.lock().map_err(|_| crate::error::Error::NoFrame {
            path: path.to_path_buf(),
        })?;
        // Another caller may have moved this reader while this one waited
        // for it; the answer may even be cached by now.
        if let Some(frame) = self.cached_treated(&key) {
            Self::count(&self.counters.treated_hits);
            return Ok(frame);
        }
        let remember = |at: i64, frame: Arc<Frame>| {
            let mut key = key.clone();
            key.source.index = at;
            self.remember_treated(key, frame);
        };
        self.pull(&mut reader, &facts, index, &remember)?
            .ok_or_else(|| crate::error::Error::NoFrame {
                path: path.to_path_buf(),
            })
    }

    /// The source frame `key` names, from the cache or a reader.
    fn source_frame(&self, facts: &MediaFacts, key: &SourceKey) -> Result<Arc<Frame>> {
        if let Some(frame) = self.cached_source(key) {
            Self::count(&self.counters.source_hits);
            return Ok(frame);
        }
        Self::count(&self.counters.source_misses);
        let path = key.path.as_path();
        // A still held in memory has no file to open: it is cut to the
        // level asked for, here, and kept like any frame.
        if let Some(source) = self.held_still(path) {
            let frame = Arc::new(crate::treat::treat_to(&source, key.width, key.height, "")?);
            self.remember_source(key.clone(), Arc::clone(&frame));
            return Ok(frame);
        }
        let shared = self.reader(
            path, key.width, key.height, None, None, key.range, key.deep, facts, key.index,
        )?;
        let mut reader = shared.lock().map_err(|_| crate::error::Error::NoFrame {
            path: path.to_path_buf(),
        })?;
        // Another caller may have moved this reader while this one waited
        // for it; the answer may even be cached by now.
        if let Some(frame) = self.cached_source(key) {
            Self::count(&self.counters.source_hits);
            return Ok(frame);
        }
        let remember = |at: i64, frame: Arc<Frame>| {
            let mut key = key.clone();
            key.index = at;
            self.remember_source(key, frame);
        };
        self.pull(&mut reader, facts, key.index, &remember)?
            .ok_or_else(|| crate::error::Error::NoFrame {
                path: path.to_path_buf(),
            })
    }

    /// Brings `reader` to `target` and returns the frame there, handing
    /// every frame decoded on the way to `remember` under its own index -
    /// the next scrub over this span is then free. `None` only when the
    /// file has no decodable picture at all.
    fn pull(
        &self,
        reader: &mut Reader,
        facts: &MediaFacts,
        target: i64,
        remember: &dyn Fn(i64, Arc<Frame>),
    ) -> Result<Option<Arc<Frame>>> {
        let rate = facts.rate;
        let next = (reader.next_index != i64::MIN).then_some(reader.next_index);
        if !facts.still && plan_access(next, target) == Access::Seek {
            let started = std::time::Instant::now();
            let result = reader.seek(rate, target);
            self.counters.seek_calls.fetch_add(1, Ordering::Relaxed);
            self.counters.seek_total_ns.fetch_add(
                u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
                Ordering::Relaxed,
            );
            result?;
        }

        if let Some(frame) = reader.held_at(target) {
            remember(target, Arc::clone(&frame));
            reader.next_index = target + 1;
            return Ok(Some(frame));
        }

        // Roll forward to the target, caching everything passed on the way.
        // Stops at end of stream too: a clip trimmed past its media's end,
        // where the last real frame is the honest answer. A frame past the
        // target, when the one before it fell short, means no frame has the
        // target's index - a still stretch in a variable-rate recording -
        // and the one before is on screen there: it is the answer, and the
        // one past is kept for the reader to hand out next. Answering with
        // the frame past showed a recording's next movement up to the
        // length of the pause early (#457).
        let mut latest: Option<Arc<Frame>> = None;
        let mut reached = i64::MIN;
        loop {
            let started = std::time::Instant::now();
            let uses_ahead_frame = reader.ahead.is_some();
            let next = reader.next_frame(rate);
            if !uses_ahead_frame {
                self.counters.decode_calls.fetch_add(1, Ordering::Relaxed);
                self.counters.decode_total_ns.fetch_add(
                    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
                    Ordering::Relaxed,
                );
            }
            let Some((index, frame, fresh)) = next? else {
                break;
            };
            if fresh {
                Self::count(&self.counters.decoded);
                remember(index, Arc::clone(&frame));
            }
            if index > target
                && let Some((before, held)) = reader.last.clone()
                && before < target
            {
                reader.ahead = Some((index, frame));
                reader.next_index = target + 1;
                remember(target, Arc::clone(&held));
                return Ok(Some(held));
            }
            reader.last = Some((index, Arc::clone(&frame)));
            latest = Some(frame);
            reached = index;
            if index >= target {
                break;
            }
        }
        // The stream ended short of the target: the last frame is the
        // answer, and it is remembered under the index asked for, so a
        // container that claims a frame more than it holds does not cost a
        // seek and a walk every time the end is asked for.
        if reached < target
            && let Some(frame) = &latest
        {
            remember(target, Arc::clone(frame));
        }

        // Nothing at all means the seek itself landed past the end of the
        // picture stream - a container whose video ends before its audio, or
        // a stated duration that lied past the clamp. The last real frame is
        // still the honest answer; it just has to be found by seeking
        // backwards until something decodes. Each retry doubles the step,
        // and the last one starts from zero, so a file with any decodable
        // picture at all cannot fail here.
        if latest.is_none() && !facts.still {
            for step in [30i64, 240, i64::MAX] {
                let from = target.saturating_sub(step).max(0);
                let seek_started = std::time::Instant::now();
                let seek_result = reader.seek(rate, from);
                self.counters.seek_calls.fetch_add(1, Ordering::Relaxed);
                self.counters.seek_total_ns.fetch_add(
                    u64::try_from(seek_started.elapsed().as_nanos()).unwrap_or(u64::MAX),
                    Ordering::Relaxed,
                );
                seek_result?;
                loop {
                    let decode_started = std::time::Instant::now();
                    let uses_ahead_frame = reader.ahead.is_some();
                    let next = reader.next_frame(rate);
                    if !uses_ahead_frame {
                        self.counters.decode_calls.fetch_add(1, Ordering::Relaxed);
                        self.counters.decode_total_ns.fetch_add(
                            u64::try_from(decode_started.elapsed().as_nanos()).unwrap_or(u64::MAX),
                            Ordering::Relaxed,
                        );
                    }
                    let Some((index, frame, _)) = next? else {
                        break;
                    };
                    Self::count(&self.counters.decoded);
                    remember(index, Arc::clone(&frame));
                    reader.last = Some((index, Arc::clone(&frame)));
                    latest = Some(frame);
                    if index >= target {
                        break;
                    }
                }
                if latest.is_some() || from == 0 {
                    break;
                }
            }
            if let Some(frame) = &latest {
                // Remember the answer under the index that was asked for, so
                // dwelling on a time past the end costs one lookup, not a
                // respawn-and-decode per request.
                remember(target, Arc::clone(frame));
            }
        }
        Ok(latest)
    }

    fn facts_for(&self, path: &Path, still: bool) -> Result<Arc<MediaFacts>> {
        if let Some(facts) = self
            .facts
            .lock()
            .ok()
            .and_then(|facts| facts.get(path).cloned())
        {
            return Ok(facts);
        }
        // Probed outside the lock: a probe opens the file, and the other
        // callers should not wait on that.
        let facts = {
            if still {
                MediaFacts {
                    rate: FrameRate::THIRTY,
                    still: true,
                    frames: None,
                    size: None,
                }
            } else {
                let info = probe::probe(path)?;
                // Indexed at the cadence, not the average: a variable-rate
                // recording's frames at its average shared slots while it
                // moved - a 60 fps screen capture that averaged 23 played
                // at 23 - and fell between slots elsewhere.
                let rate = info
                    .video
                    .as_ref()
                    .map(|video| video.cadence)
                    .unwrap_or(FrameRate::THIRTY);
                let size = info
                    .video
                    .as_ref()
                    .map(|video| (video.width, video.height))
                    .filter(|(width, height)| *width > 0 && *height > 0);
                // Ceil rather than floor: undercounting by one would clamp
                // legitimate requests for the true last frame.
                let frames = info
                    .duration
                    .map(|duration| (duration * rate.fps()).ceil())
                    .filter(|count| *count > 0);
                MediaFacts {
                    rate,
                    still: false,
                    frames,
                    size,
                }
            }
        };
        let facts = Arc::new(facts);
        if let Ok(mut known) = self.facts.lock() {
            known
                .entry(path.to_path_buf())
                .or_insert_with(|| Arc::clone(&facts));
        }
        Ok(facts)
    }

    /// The warm reader for this identity best placed for `target` - see
    /// [`Readers::claim`] - opened at `target` when there is none, evicting
    /// the coldest reader when the pool is full. Positioning an existing
    /// reader is the caller's job, under the reader's own lock.
    fn reader(
        &self,
        path: &Path,
        width: u32,
        height: u32,
        chain: Option<&str>,
        pre: Option<&str>,
        range: Option<ColorRange>,
        deep: bool,
        facts: &MediaFacts,
        target: i64,
    ) -> Result<Arc<Mutex<Reader>>> {
        let key = (
            path.to_path_buf(),
            width,
            height,
            chain.map(str::to_owned),
            pre.map(str::to_owned),
            range,
            deep,
        );
        {
            let mut readers = self
                .readers
                .lock()
                .map_err(|_| crate::error::Error::NoFrame {
                    path: path.to_path_buf(),
                })?;
            if let Some(reader) = readers.claim(&key, target) {
                return Ok(reader);
            }
        }

        // Opened outside the lock: opening a file and seeking it is the slow
        // part, and nobody else needs to wait for it. A decode in flight on
        // an evicted reader finishes on its own handle.
        let opened = Arc::new(Mutex::new(Reader::open(
            path,
            width,
            height,
            chain,
            pre,
            range,
            deep,
            facts.rate,
            facts.still,
            target,
        )?));
        let mut readers = self
            .readers
            .lock()
            .map_err(|_| crate::error::Error::NoFrame {
                path: path.to_path_buf(),
            })?;
        if let Some(reader) = readers.claim(&key, target) {
            // Someone else opened a reader for this ground meanwhile, or
            // filled the key; theirs wins.
            return Ok(reader);
        }
        while readers.warm.len() >= readers.max {
            readers.warm.remove(0);
        }
        readers.warm.push(Warm {
            key,
            reader: Arc::clone(&opened),
            aim: target,
            touched: std::time::Instant::now(),
        });
        Ok(opened)
    }

    /// Releases decoded pixel buffers and warm decoders under memory pressure.
    ///
    /// Unlike `clear`, this keeps probed media facts and the project's proxy
    /// and scrub mappings, so a memory trim does not silently change which
    /// media representation playback and scrubbing use.
    pub fn trim_memory(&self) {
        if let Ok(mut readers) = self.readers.lock() {
            readers.warm.clear();
        }
        if let Ok(mut cache) = self.sources.lock() {
            let budget = cache.budget;
            *cache = FrameCache::new(budget);
        }
        if let Ok(mut cache) = self.treated.lock() {
            let budget = cache.budget;
            *cache = FrameCache::new(budget);
        }
        if let Ok(mut held) = self.memory.lock() {
            held.clear();
        }
    }

    /// Drops every warm reader, cached frame, held still and adopted proxy
    /// or scrub mapping - for when the media set changes wholesale, like
    /// closing a project.
    pub fn clear(&self) {
        if let Ok(mut readers) = self.readers.lock() {
            readers.warm.clear();
        }
        if let Ok(mut facts) = self.facts.lock() {
            facts.clear();
        }
        if let Ok(mut cache) = self.sources.lock() {
            let budget = cache.budget;
            *cache = FrameCache::new(budget);
        }
        if let Ok(mut cache) = self.treated.lock() {
            let budget = cache.budget;
            *cache = FrameCache::new(budget);
        }
        if let Ok(mut held) = self.memory.lock() {
            held.clear();
        }
        if let Ok(mut proxies) = self.proxies.lock() {
            proxies.clear();
        }
        if let Ok(mut scrubs) = self.scrubs.lock() {
            scrubs.clear();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
