//! Undo/redo for table edits.

use std::collections::HashSet;

use super::store::Store;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    EditCell {
        id: u32,
        col: usize,
        old: String,
        new: String,
    },
    /// Rows inserted at document position `pos`.
    InsertRows { pos: usize, ids: Vec<u32> },
    /// Rows removed, as `(document_position, id)` in ascending position order.
    DeleteRows { removed: Vec<(usize, u32)> },
}

/// What changed, so the UI can refresh the right rows.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    CellChanged { id: u32 },
    RowsChanged,
}

#[derive(Default)]
pub struct History {
    undo: Vec<(u64, Command)>,
    redo: Vec<(u64, Command)>,
    next_serial: u64,
    /// Serial of the command at the top of the undo stack when last saved (0 = none).
    saved_serial: u64,
}

impl History {
    /// Record a command that has already been applied to the store.
    pub fn push(&mut self, cmd: Command) {
        self.next_serial += 1;
        self.undo.push((self.next_serial, cmd));
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn top_serial(&self) -> u64 {
        self.undo.last().map_or(0, |(s, _)| *s)
    }

    pub fn is_dirty(&self) -> bool {
        self.top_serial() != self.saved_serial
    }

    pub fn mark_saved(&mut self) {
        self.saved_serial = self.top_serial();
    }

    pub fn undo(&mut self, store: &mut Store) -> Option<Effect> {
        let (serial, cmd) = self.undo.pop()?;
        let effect = apply(store, &cmd, true);
        self.redo.push((serial, cmd));
        Some(effect)
    }

    pub fn redo(&mut self, store: &mut Store) -> Option<Effect> {
        let (serial, cmd) = self.redo.pop()?;
        let effect = apply(store, &cmd, false);
        self.undo.push((serial, cmd));
        Some(effect)
    }
}

fn apply(store: &mut Store, cmd: &Command, reverse: bool) -> Effect {
    match (cmd, reverse) {
        (Command::EditCell { id, col, old, new }, _) => {
            store.set_cell(*id, *col, if reverse { old } else { new });
            Effect::CellChanged { id: *id }
        }
        (Command::InsertRows { ids, .. }, true) => {
            store.remove_ids(&ids.iter().copied().collect::<HashSet<_>>());
            Effect::RowsChanged
        }
        (Command::InsertRows { pos, ids }, false) => {
            store.insert_ids(*pos, ids);
            Effect::RowsChanged
        }
        (Command::DeleteRows { removed }, true) => {
            store.restore(removed);
            Effect::RowsChanged
        }
        (Command::DeleteRows { removed }, false) => {
            store.remove_ids(&removed.iter().map(|&(_, id)| id).collect());
            Effect::RowsChanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::loader::load_bytes;

    #[test]
    fn undo_redo_round_trip() {
        let mut s = load_bytes(b"a,b\n1,x\n2,y\n3,z\n", |_| {}).unwrap();
        let mut h = History::default();
        assert!(!h.is_dirty());

        let old = s.set_cell(1, 1, "Y");
        h.push(Command::EditCell {
            id: 1,
            col: 1,
            old,
            new: "Y".into(),
        });
        let ids = s.insert_new_rows(1, 1);
        h.push(Command::InsertRows { pos: 1, ids });
        let removed = s.remove_ids(&[0].into_iter().collect());
        h.push(Command::DeleteRows { removed });
        assert_eq!(s.order(), &[3, 1, 2]);
        assert!(h.is_dirty());
        h.mark_saved();
        assert!(!h.is_dirty());

        h.undo(&mut s);
        assert_eq!(s.order(), &[0, 3, 1, 2]);
        assert!(h.is_dirty());
        h.undo(&mut s);
        assert_eq!(s.order(), &[0, 1, 2]);
        assert_eq!(h.undo(&mut s), Some(Effect::CellChanged { id: 1 }));
        assert_eq!(s.cell(1, 1), "y");
        assert!(h.undo(&mut s).is_none());

        h.redo(&mut s);
        h.redo(&mut s);
        h.redo(&mut s);
        assert_eq!(s.order(), &[3, 1, 2]);
        assert_eq!(s.cell(1, 1), "Y");
        assert!(!h.is_dirty());
    }
}
