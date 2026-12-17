//! Drop targets (folders, Trash, bookmarks), found by both kinds of drags.
//!
//! A drag inside the window knows its target by the pointer entering it. A
//! drag from another application moves no pointer in iced: only the
//! position the compositor gives on the data device. Each target drawn is
//! therefore registered and wrapped in a container with its own id, and
//! `find` walks the widget tree for the innermost one under that position,
//! scrolling included.

use iced::advanced::widget::operation::{Operation, Outcome, Scrollable};
use iced::advanced::widget::{Id, operate};
use iced::widget::{MouseArea, container};
use iced::{Element, Point, Rectangle, Task, Vector};

use crate::app::{App, DropTarget, Message};

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn zone_id(target: &DropTarget, occurrence: usize) -> Id {
    match target {
        DropTarget::Trash => Id::from(format!("drop-trash-{occurrence}")),
        DropTarget::Bookmark => Id::from(format!("drop-bookmark-{occurrence}")),
        DropTarget::Directory(path) => {
            let digest = fnv1a64(path.as_os_str().as_encoded_bytes());
            Id::from(format!("drop-dir-{digest:016x}-{occurrence}"))
        }
    }
}

/// Makes `area` a place where files can be dropped on `target`.
pub fn drop_zone<'a>(
    app: &App,
    target: DropTarget,
    area: MouseArea<'a, Message>,
) -> Element<'a, Message> {
    let id = {
        let mut zones = app.drop_zones.borrow_mut();
        let occurrence = zones.iter().filter(|(_, t)| t == &target).count();
        let id = zone_id(&target, occurrence);
        zones.push((id.clone(), target.clone()));
        id
    };
    container(
        area.on_enter(Message::DragEnter(target.clone()))
            .on_exit(Message::DragExit(target)),
    )
    .id(id)
    .into()
}

/// The drop target drawn under `point` (window coordinates, logical
/// pixels), if any. Returns `None` while a modal or menu covers the view.
pub fn find(app: &App, point: Point) -> Task<Option<DropTarget>> {
    if app.dialog.is_some() || app.context_menu.is_some() || app.view_menu_open {
        return Task::done(None);
    }
    let zones = app.drop_zones.borrow().clone();
    operate(Find {
        point,
        zones,
        depth: 0,
        clips: Vec::new(),
        found: None,
    })
}

struct Find {
    point: Point,
    zones: Vec<(Id, DropTarget)>,
    /// Depth of the widget being operated on.
    depth: usize,
    /// Scrollables around it: their depth, the translation of what they
    /// hold (theirs and their parents'), and what they show of the window.
    clips: Vec<(usize, Vector, Rectangle)>,
    found: Option<DropTarget>,
}

impl Find {
    fn translation(&self) -> Vector {
        self.clips
            .last()
            .map_or(Vector::new(0.0, 0.0), |&(_, translation, _)| translation)
    }
}

impl Operation<Option<DropTarget>> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<DropTarget>>)) {
        self.depth += 1;
        operate(self);
        self.depth -= 1;
        // The scrollable that asked for this traversal is behind us.
        while self
            .clips
            .last()
            .is_some_and(|&(depth, _, _)| depth >= self.depth)
        {
            self.clips.pop();
        }
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        let outer = self.translation();
        self.clips
            .push((self.depth, outer + translation, bounds - outer));
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        let Some(id) = id else {
            return;
        };
        let Some((_, target)) = self.zones.iter().find(|(zone, _)| zone == id) else {
            return;
        };
        let shown = bounds - self.translation();
        let point = self.point;
        if shown.contains(point) && self.clips.iter().all(|(_, _, clip)| clip.contains(point)) {
            // Traversal goes outside in: the last one found is the innermost.
            self.found = Some(target.clone());
        }
    }

    fn finish(&self) -> Outcome<Option<DropTarget>> {
        Outcome::Some(self.found.clone())
    }
}
