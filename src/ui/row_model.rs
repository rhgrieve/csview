//! A lazy `gio::ListModel` over a view (`Vec<u32>` of row ids).
//!
//! Items are created on demand, so only rows the ColumnView actually shows
//! become GObjects. GTK's own sort/filter models are deliberately not used:
//! they would materialize every row.

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod item_imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct RowItem {
        pub id: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowItem {
        const NAME: &'static str = "CsvRowItem";
        type Type = super::RowItem;
    }

    impl ObjectImpl for RowItem {}
}

glib::wrapper! {
    pub struct RowItem(ObjectSubclass<item_imp::RowItem>);
}

impl RowItem {
    pub fn new(id: u32) -> RowItem {
        let item: RowItem = glib::Object::new();
        item.imp().id.set(id);
        item
    }

    pub fn id(&self) -> u32 {
        self.imp().id.get()
    }
}

mod model_imp {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct RowModel {
        pub view: RefCell<Vec<u32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowModel {
        const NAME: &'static str = "CsvRowModel";
        type Type = super::RowModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for RowModel {}

    impl ListModelImpl for RowModel {
        fn item_type(&self) -> glib::Type {
            RowItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.view.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            let id = *self.view.borrow().get(position as usize)?;
            Some(RowItem::new(id).upcast())
        }
    }
}

glib::wrapper! {
    pub struct RowModel(ObjectSubclass<model_imp::RowModel>) @implements gio::ListModel;
}

impl Default for RowModel {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl RowModel {
    pub fn len(&self) -> usize {
        self.imp().view.borrow().len()
    }

    pub fn id_at(&self, pos: u32) -> Option<u32> {
        self.imp().view.borrow().get(pos as usize).copied()
    }

    pub fn ids_at(&self, positions: &[u32]) -> Vec<u32> {
        let v = self.imp().view.borrow();
        positions
            .iter()
            .filter_map(|&p| v.get(p as usize).copied())
            .collect()
    }

    pub fn position_of(&self, id: u32) -> Option<u32> {
        self.imp()
            .view
            .borrow()
            .iter()
            .position(|&x| x == id)
            .map(|p| p as u32)
    }

    /// Snapshot of the view (for background jobs).
    pub fn view(&self) -> Vec<u32> {
        self.imp().view.borrow().clone()
    }

    pub fn set_view(&self, view: Vec<u32>) {
        let old = self.imp().view.replace(view).len() as u32;
        let new = self.len() as u32;
        self.items_changed(0, old, new);
    }

    /// Ask GTK to rebind one row (after its content changed).
    pub fn refresh_id(&self, id: u32) {
        if let Some(pos) = self.position_of(id) {
            self.items_changed(pos, 1, 1);
        }
    }

    /// Rebind everything without changing the view.
    pub fn refresh_all(&self) {
        let n = self.len() as u32;
        self.items_changed(0, n, n);
    }

    pub fn insert(&self, pos: u32, ids: &[u32]) {
        let pos = pos.min(self.len() as u32);
        self.imp()
            .view
            .borrow_mut()
            .splice(pos as usize..pos as usize, ids.iter().copied());
        self.items_changed(pos, 0, ids.len() as u32);
    }

    /// Remove the given view positions, emitting one change per contiguous run.
    pub fn remove_positions(&self, positions: &[u32]) {
        let mut ps = positions.to_vec();
        ps.sort_unstable();
        ps.dedup();
        // Walk runs from the end so earlier positions stay valid.
        let mut i = ps.len();
        while i > 0 {
            let end = ps[i - 1];
            let mut start = end;
            i -= 1;
            while i > 0 && ps[i - 1] + 1 == start {
                start -= 1;
                i -= 1;
            }
            self.imp()
                .view
                .borrow_mut()
                .drain(start as usize..=end as usize);
            self.items_changed(start, end - start + 1, 0);
        }
    }
}
