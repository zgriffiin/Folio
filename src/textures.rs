//! GPU textures of rendered pages, kept within a size limit.

use crate::doc::PageRef;
use crate::worker::RenderKey;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet};

/// About 160 MB of RGBA pixels.
const BUDGET_BYTES: usize = 160 << 20;

struct Entry {
    texture: TextureHandle,
    bytes: usize,
    last_used: u64,
    /// A render of the page before a change; it shows until the new render is ready.
    stale: bool,
}

#[derive(Default)]
pub struct Textures {
    entries: HashMap<RenderKey, Entry>,
    bytes: usize,
    frame: u64,
    /// The renders the UI asked for this frame: viewer pages, then thumbnails, then prefetch.
    wanted: [Vec<RenderKey>; 3],
    /// Renders that failed; they are not asked for again.
    failed: HashSet<RenderKey>,
}

/// The widest render, a multiple of `step`, at which a page shown at `size` still fits in one
/// GPU texture of `max_side` pixels on each side. A page too thin for even one `step` gets
/// the widest render below it that fits, and at least 1 pixel.
pub fn widest_render(size: egui::Vec2, step: u32, max_side: usize) -> u32 {
    // Some GPUs allow more than the engine renders.
    let max_side = max_side.min(crate::engine::MAX_RENDER_SIDE as usize);
    let aspect = (size.x / size.y.max(1.0)).min(1.0);
    let fits = (max_side.saturating_sub(1) as f32 * aspect) as u32;
    if fits < step { fits.max(1) } else { fits / step * step }
}

#[derive(Clone, Copy)]
pub enum Priority {
    Viewer = 0,
    Thumbnail = 1,
    Prefetch = 2,
}

impl Textures {
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        for list in &mut self.wanted {
            list.clear();
        }
    }

    pub fn take_wanted(&mut self) -> Vec<RenderKey> {
        self.wanted.iter_mut().flat_map(std::mem::take).collect()
    }

    pub fn insert(&mut self, ctx: &egui::Context, key: RenderKey, image: ColorImage) {
        let bytes = image.pixels.len() * 4;
        let texture = ctx.load_texture(format!("page-{key:?}"), image, TextureOptions::LINEAR);
        self.bytes += bytes;
        let entry = Entry {
            texture,
            bytes,
            last_used: self.frame,
            stale: false,
        };
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
        self.evict();
    }

    pub fn mark_failed(&mut self, key: RenderKey) {
        self.failed.insert(key);
    }

    /// The texture for `page` at `width`, asking for a render when it is missing.
    /// Until the render is ready, the closest other size of the same page stands in.
    pub fn get(&mut self, page: PageRef, width: u32, priority: Priority) -> Option<TextureHandle> {
        let key = RenderKey { page, width };
        let frame = self.frame;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = frame;
            if entry.stale && !self.failed.contains(&key) {
                self.wanted[priority as usize].push(key);
            }
            return Some(entry.texture.clone());
        }
        if !self.failed.contains(&key) {
            self.wanted[priority as usize].push(key);
        }
        let stand_in = self
            .entries
            .iter_mut()
            .filter(|(k, _)| k.page == page)
            .min_by_key(|(k, _)| k.width.abs_diff(width))?
            .1;
        stand_in.last_used = frame;
        Some(stand_in.texture.clone())
    }

    /// Asks for a render ahead of time, behind everything already asked for this frame.
    /// A prefetched texture counts as used, so eviction does not drop it and render it again.
    pub fn prefetch(&mut self, page: PageRef, width: u32) {
        let key = RenderKey { page, width };
        match self.entries.get_mut(&key) {
            Some(entry) => {
                entry.last_used = self.frame;
                if entry.stale && !self.failed.contains(&key) {
                    self.wanted[Priority::Prefetch as usize].push(key);
                }
            }
            None if !self.failed.contains(&key) => self.wanted[Priority::Prefetch as usize].push(key),
            None => {}
        }
    }

    /// Whether `page` has a render of its own, not only one from before a change.
    pub fn is_fresh(&self, page: PageRef) -> bool {
        self.entries.iter().any(|(k, e)| k.page == page && !e.stale)
    }

    /// Shows the renders of source `from` for the pages of `to`, a changed copy of it, until
    /// `to` is rendered. The copies share the textures, so they count no bytes.
    pub fn carry(&mut self, from: crate::doc::SourceId, to: crate::doc::SourceId) {
        let carried: Vec<(RenderKey, Entry)> = self
            .entries
            .iter()
            .filter(|(k, _)| k.page.source == from)
            .map(|(k, e)| {
                let key = RenderKey {
                    page: PageRef { source: to, ..k.page },
                    width: k.width,
                };
                let entry = Entry {
                    texture: e.texture.clone(),
                    bytes: 0,
                    last_used: e.last_used,
                    stale: true,
                };
                (key, entry)
            })
            .collect();
        self.entries.extend(carried);
    }

    /// Drops the least recently used textures that were not used this frame until the cache
    /// fits its budget.
    fn evict(&mut self) {
        if self.bytes <= BUDGET_BYTES {
            return;
        }
        let mut old: Vec<(RenderKey, u64)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used < self.frame)
            .map(|(k, e)| (*k, e.last_used))
            .collect();
        old.sort_unstable_by_key(|(_, used)| *used);
        for (key, _) in old {
            if self.bytes <= BUDGET_BYTES {
                break;
            }
            if let Some(entry) = self.entries.remove(&key) {
                self.bytes -= entry.bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A render at the widest width fits both the GPU and the engine's own limit, whichever is
    /// smaller, so the engine never refuses a render the UI asked for.
    #[test]
    fn the_widest_render_fits_the_gpu_and_the_engine() {
        let cases = [
            (10.0, 2000.0, 32768),
            (2.0, 1000.0, 16384),
            (0.4, 200.0, 2048),
            (612.0, 792.0, 32768),
            (2000.0, 10.0, 32768),
        ];
        for (w, h, gpu) in cases {
            let limit = gpu.min(crate::engine::MAX_RENDER_SIDE as usize) as f32;
            let width = widest_render(egui::vec2(w, h), 64, gpu) as f32;
            let height = (width * h / w).round();
            assert!(
                width <= limit && height <= limit,
                "{w}x{h} on a {gpu} GPU: {width}x{height}"
            );
        }
    }
}
