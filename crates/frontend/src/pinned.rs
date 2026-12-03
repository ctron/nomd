//! The user's pinned desks, shown in the navigation bar.

use leptos::prelude::*;
use nomd_common::api::Desk;

/// `(id, name)` of the pinned desks, ordered by name.
#[derive(Clone, Copy)]
pub struct Pinned(pub RwSignal<Vec<(i64, String)>>);

impl Pinned {
    pub fn new() -> Self {
        Self(RwSignal::new(Vec::new()))
    }

    /// Load the pinned desks from the server.
    pub fn reload(self) {
        leptos::task::spawn_local(async move {
            if let Ok(list) = crate::api::desks().await {
                self.set_all(&list);
            }
        });
    }

    pub fn set_all(self, desks: &[Desk]) {
        let mut pins: Vec<_> = desks.iter().filter(|d| d.pinned).map(|d| (d.id, d.name.clone())).collect();
        pins.sort_by(|a, b| a.1.cmp(&b.1));
        self.0.set(pins);
    }

    /// Follow a change of one desk (pinned, unpinned or renamed).
    pub fn update(self, d: &Desk) {
        let current = self.0.with_untracked(|p| p.iter().find(|(id, _)| *id == d.id).map(|(_, n)| n.clone()));
        match (current, d.pinned) {
            (None, false) => {}
            (Some(name), true) if name == d.name => {}
            _ => self.0.update(|p| {
                p.retain(|(id, _)| *id != d.id);
                if d.pinned {
                    p.push((d.id, d.name.clone()));
                    p.sort_by(|a, b| a.1.cmp(&b.1));
                }
            }),
        }
    }

    pub fn remove(self, id: i64) {
        if self.0.with_untracked(|p| p.iter().any(|(i, _)| *i == id)) {
            self.0.update(|p| p.retain(|(i, _)| *i != id));
        }
    }
}
