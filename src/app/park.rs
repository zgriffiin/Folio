//! Asks the worker to move copies of PDFs that only undo or redo can reach out of memory.
//!
//! Every filled-in field or added signature makes a copy of the whole PDF, and undo keeps each
//! one. Copies more than one step back or forward are parked in temporary files (see
//! `engine/park.rs`); the worker loads a copy again when anything needs it. The worker parks
//! only such copies, so asking it to park a PDF as the user opened it does nothing.

use super::App;
use crate::doc::SourceId;
use crate::worker::Command;
use std::collections::HashSet;

#[derive(Default)]
pub(crate) struct Parking {
    /// Each tab's id and the revision of its page list when sources were last looked at.
    seen: Vec<(u64, u64)>,
    /// Sources asked to be parked that are not at hand again since.
    parked: HashSet<SourceId>,
}

impl App {
    /// Parks the sources that no tab shows now or one step away, once a page list changed.
    pub(crate) fn park_sources(&mut self) {
        let seen: Vec<(u64, u64)> = self.tabs.iter().map(|t| (t.id, t.doc.revision())).collect();
        if seen == self.parking.seen {
            return;
        }
        self.parking.seen = seen;
        let mut at_hand: HashSet<SourceId> = self.tabs.iter().flat_map(|t| t.doc.sources_at_hand()).collect();
        at_hand.extend(self.printing.iter().flat_map(|p| p.sources.iter().copied()));
        at_hand.extend(self.saving.values().flatten().flatten().map(|p| p.source));
        let parking = &mut self.parking.parked;
        parking.retain(|id| !at_hand.contains(id) && self.sizes.contains_key(id));
        let park: Vec<SourceId> = self
            .sizes
            .keys()
            .filter(|id| !at_hand.contains(id) && !parking.contains(id))
            .copied()
            .collect();
        if !park.is_empty() {
            parking.extend(park.iter().copied());
            self.worker.send(Command::Park(park));
        }
    }
}
