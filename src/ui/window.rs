//! The main window: one window per open file.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, RwLock};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::row_model::{RowItem, RowModel};
use super::stats_panel::StatsPanel;
use super::{filter_dialog, format, shortcuts};
use crate::APP_ID;
use crate::model::history::{Command, Effect, History};
use crate::model::links::{Link, find_links};
use crate::model::query::{self, Query, SortCol};
use crate::model::store::Store;
use crate::model::{loader, stats, writer};

const CELL_KEY: &str = "csview-cell";
/// The `Vec<Link>` found in a cell widget's displayed text.
const LINKS_KEY: &str = "csview-links";

pub struct Inner {
    pub win: adw::ApplicationWindow,
    store: Arc<RwLock<Store>>,
    history: RefCell<History>,
    query: RefCell<Query>,
    query_gen: Cell<u64>,
    stats_gen: Cell<u64>,
    state: Cell<State>,
    force_close: Cell<bool>,

    model: RowModel,
    selection: gtk::MultiSelection,
    column_view: gtk::ColumnView,
    gutter: gtk::ColumnViewColumn,
    columns: RefCell<Vec<gtk::ColumnViewColumn>>,
    /// The column that fills spare width: `(index, estimated width)`.
    fill_col: Cell<Option<(usize, i32)>>,
    /// The active cell: (row id, column index).
    active: Cell<Option<(u32, usize)>>,
    /// Cell widgets currently bound, so the active cell can be highlighted and
    /// the editor popover anchored to it.
    bound: RefCell<HashMap<(u32, usize), gtk::Widget>>,
    /// Wrap long cell text onto several lines (app-wide "app.wrap" state).
    wrap: Cell<bool>,
    /// The cell being edited in the popover.
    editing: Cell<Option<(u32, usize)>>,

    title: adw::WindowTitle,
    stack: gtk::Stack,
    progress: gtk::ProgressBar,
    toasts: adw::ToastOverlay,
    search_bar: gtk::SearchBar,
    search_entry: gtk::SearchEntry,
    chips: gtk::Box,
    chips_revealer: gtk::Revealer,
    split: adw::OverlaySplitView,
    stats: StatsPanel,
    dialect_label: gtk::Label,
    position_label: gtk::Label,
    no_results: adw::StatusPage,
    editor: gtk::Popover,
    /// Lets the user pick a link when a cell holds several.
    link_menu: gtk::PopoverMenu,
    /// Invisible widget styled with the accent colour; link spans copy its colour.
    link_probe: gtk::Box,
    editor_entry: gtk::Entry,
    editor_label: gtk::Label,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Empty,
    Loading,
    Loaded,
}

#[derive(Clone)]
pub struct Window(Rc<Inner>);

#[derive(Clone)]
struct WeakWindow(Weak<Inner>);

impl WeakWindow {
    fn upgrade(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

impl Deref for Window {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// Clone a weak handle into a closure: `weak!(self, |this, args...| body)`.
macro_rules! weak {
    ($w:expr, |$this:ident $(, $arg:pat_param)*| $body:expr) => {{
        let weak = $w.downgrade();
        move |$($arg),*| {
            let Some($this) = weak.upgrade() else { return Default::default() };
            $body
        }
    }};
    ($w:expr, $default:expr, |$this:ident $(, $arg:pat_param)*| $body:expr) => {{
        let weak = $w.downgrade();
        move |$($arg),*| {
            let Some($this) = weak.upgrade() else { return $default };
            $body
        }
    }};
}

impl Window {
    fn downgrade(&self) -> WeakWindow {
        WeakWindow(Rc::downgrade(&self.0))
    }

    pub fn new(app: &adw::Application) -> Window {
        // ----- Header bar -----
        let title = adw::WindowTitle::new("CSView", "");
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&title));

        let open_btn = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Open… (Ctrl+O)")
            .action_name("win.open")
            .build();
        let save_btn = gtk::Button::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text("Save (Ctrl+S)")
            .action_name("win.save")
            .build();
        header.pack_start(&open_btn);
        header.pack_start(&save_btn);

        let menu_btn = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Main Menu")
            .menu_model(&primary_menu())
            .primary(true)
            .build();
        let stats_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text("Column Statistics (F9)")
            .build();
        let search_btn = gtk::ToggleButton::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text("Search (Ctrl+F)")
            .build();
        header.pack_end(&menu_btn);
        header.pack_end(&stats_btn);
        header.pack_end(&search_btn);

        // ----- Search bar + filter chips -----
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Search all columns")
            .width_request(360)
            .build();
        let search_bar = gtk::SearchBar::builder().child(&search_entry).build();
        search_bar.connect_entry(&search_entry);
        search_btn
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        let chips = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let chips_scroll = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&chips)
            .build();
        let chips_revealer = gtk::Revealer::builder().child(&chips_scroll).build();
        chips_revealer.add_css_class("filter-bar");

        // ----- Grid -----
        let model = RowModel::default();
        let selection = gtk::MultiSelection::new(Some(model.clone()));
        let column_view = gtk::ColumnView::builder()
            .model(&selection)
            .show_row_separators(true)
            .show_column_separators(true)
            .reorderable(true)
            .css_classes(["data-table", "csview-grid"])
            .build();
        let gutter = gtk::ColumnViewColumn::builder()
            .title("#")
            .fixed_width(64)
            .sorter(&noop_sorter())
            .build();
        column_view.append_column(&gutter);

        let grid_scroll = gtk::ScrolledWindow::builder()
            .child(&column_view)
            .vexpand(true)
            .hexpand(true)
            .build();
        let no_results = adw::StatusPage::builder()
            .icon_name("edit-find-symbolic")
            .title("No Matching Rows")
            .description("Try a different search, or remove a filter.")
            .visible(false)
            .css_classes(["compact"])
            .build();
        let grid_overlay = gtk::Overlay::builder().child(&grid_scroll).build();
        grid_overlay.add_overlay(&no_results);

        let stats = StatsPanel::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .content(&grid_overlay)
            .sidebar(&stats.root)
            .show_sidebar(false)
            .min_sidebar_width(300.0)
            .max_sidebar_width(380.0)
            .build();
        stats_btn
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        // ----- Empty + loading pages -----
        let open_big = gtk::Button::builder()
            .label("Open File…")
            .halign(gtk::Align::Center)
            .action_name("win.open")
            .css_classes(["pill", "suggested-action"])
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name(APP_ID)
            .title("Open a CSV File")
            .description("Drop a file here, or press Ctrl+O.\nComma, semicolon, tab and pipe-separated files all work.")
            .child(&open_big)
            .build();
        empty.add_css_class("empty-page");

        let progress = gtk::ProgressBar::builder()
            .width_request(280)
            .halign(gtk::Align::Center)
            .build();
        let loading = adw::StatusPage::builder()
            .title("Loading…")
            .child(&progress)
            .build();

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&loading, Some("loading"));
        stack.add_named(&split, Some("table"));

        // ----- Status bar -----
        let dialect_label = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        let position_label = gtk::Label::builder().xalign(1.0).build();
        let status = gtk::Box::builder().css_classes(["statusbar"]).build();
        status.append(&dialect_label);
        let link_probe = gtk::Box::builder().css_classes(["link-probe"]).build();
        status.append(&link_probe);
        status.append(&position_label);
        let status_revealer = gtk::Revealer::builder().child(&status).build();
        stack
            .bind_property("visible-child-name", &status_revealer, "reveal-child")
            .transform_to(|_, name: Option<String>| Some(name.as_deref() == Some("table")))
            .sync_create()
            .build();

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.add_top_bar(&search_bar);
        toolbar.add_top_bar(&chips_revealer);
        toolbar.add_bottom_bar(&status_revealer);
        toolbar.set_content(Some(&stack));
        toolbar.set_top_bar_style(adw::ToolbarStyle::Raised);

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar));

        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title("CSView")
            .default_width(1180)
            .default_height(760)
            .width_request(360)
            .height_request(300)
            .content(&toasts)
            .build();

        let bp = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").unwrap());
        bp.add_setter(&split, "collapsed", Some(&true.to_value()));
        win.add_breakpoint(bp);

        // ----- Cell editor popover -----
        let editor_label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption-heading", "dim-label"])
            .build();
        let editor_entry = gtk::Entry::builder().width_request(320).build();
        let editor_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        editor_box.append(&editor_label);
        editor_box.append(&editor_entry);
        let editor = gtk::Popover::builder()
            .child(&editor_box)
            .position(gtk::PositionType::Bottom)
            .build();
        editor.add_css_class("cell-editor");
        editor.set_parent(&column_view);
        let link_menu = gtk::PopoverMenu::from_model(None::<&gio::MenuModel>);
        link_menu.set_has_arrow(true);
        link_menu.set_parent(&column_view);

        let this = Window(Rc::new(Inner {
            win,
            store: Arc::new(RwLock::new(Store::default())),
            history: RefCell::default(),
            query: RefCell::default(),
            query_gen: Cell::new(0),
            stats_gen: Cell::new(0),
            state: Cell::new(State::Empty),
            force_close: Cell::new(false),
            model,
            selection,
            column_view,
            gutter,
            columns: RefCell::default(),
            fill_col: Cell::new(None),
            active: Cell::new(None),
            bound: RefCell::default(),
            wrap: Cell::new(app_wrap_state(app)),
            editing: Cell::new(None),
            title,
            stack,
            progress,
            toasts,
            search_bar,
            search_entry,
            chips,
            chips_revealer,
            split,
            stats,
            dialect_label,
            position_label,
            no_results,
            editor,
            link_menu,
            link_probe,
            editor_entry,
            editor_label,
        }));
        this.setup_gutter();
        this.setup_actions();
        this.setup_signals();
        this.update_chrome();

        // Link spans carry an explicit colour; refresh it when the theme changes.
        let sm = adw::StyleManager::default();
        let recolor = {
            let weak = this.downgrade();
            move || {
                let weak = weak.clone();
                // Let the CSS update first, then read the new accent colour.
                glib::idle_add_local_once(move || {
                    if let Some(this) = weak.upgrade() {
                        this.recolor_links();
                    }
                });
            }
        };
        let r = recolor.clone();
        sm.connect_dark_notify(move |_| r());
        let r = recolor.clone();
        sm.connect_high_contrast_notify(move |_| r());
        sm.connect_notify_local(Some("accent-color"), move |_, _| recolor());

        // In wrap mode the fill column needs a real width (see fit_columns).
        if let Some(h) = this.column_view.hadjustment() {
            h.connect_page_size_notify(weak!(this, |this, _| {
                let this = this.clone();
                glib::idle_add_local_once(move || this.fit_columns());
            }));
        }

        // Follow the app-wide "Wrap Text" toggle.
        if let Some(action) = app.lookup_action("wrap") {
            action.connect_state_notify(weak!(this, |this, a| {
                let on = a.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
                this.set_wrap(on);
            }));
        }

        // Keep the window state alive until the window is destroyed.
        let keep = RefCell::new(Some(this.clone()));
        this.win.connect_destroy(move |_| {
            if let Some(w) = keep.take() {
                w.editor.unparent();
                w.link_menu.unparent();
            }
        });
        this
    }

    pub fn present(&self) {
        self.win.present();
    }

    // ------------------------------------------------------------------
    // Setup
    // ------------------------------------------------------------------

    fn setup_gutter(&self) {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, obj| {
            let cell = obj.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let label = gtk::Inscription::builder()
                .xalign(1.0)
                .yalign(0.0)
                .css_classes(["row-number"])
                .build();
            cell.set_child(Some(&label));
            cell.set_focusable(false);
        });
        factory.connect_bind(weak!(self, |this, _, obj| {
            let cell = obj.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let Some(item) = cell.item().and_downcast::<RowItem>() else {
                return;
            };
            let label = cell.child().and_downcast::<gtk::Inscription>().unwrap();
            let id = item.id();
            let loaded = this.store.read().unwrap().loaded_rows;
            if id < loaded {
                label.set_text(Some(&(id + 1).to_string()));
                label.remove_css_class("new-row");
            } else {
                label.set_text(Some("new"));
                label.add_css_class("new-row");
            }
        }));
        self.gutter.set_factory(Some(&factory));
    }

    fn setup_actions(&self) {
        let win = &self.win;
        let add = |name: &str, f: Box<dyn Fn()>| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(move |_, _| f());
            win.add_action(&a);
        };
        add("open", Box::new(weak!(self, |this| this.open_dialog())));
        add("save", Box::new(weak!(self, |this| this.save(false))));
        add("save-as", Box::new(weak!(self, |this| this.save(true))));
        add("undo", Box::new(weak!(self, |this| this.undo_redo(true))));
        add("redo", Box::new(weak!(self, |this| this.undo_redo(false))));
        add(
            "find",
            Box::new(weak!(self, |this| {
                this.search_bar.set_search_mode(true);
                this.search_entry.grab_focus();
            })),
        );
        add(
            "toggle-stats",
            Box::new(weak!(self, |this| {
                this.split.set_show_sidebar(!this.split.shows_sidebar());
            })),
        );
        add(
            "edit-cell",
            Box::new(weak!(self, |this| this.edit_active())),
        );
        add(
            "insert-row",
            Box::new(weak!(self, |this| this.insert_row())),
        );
        add(
            "delete-rows",
            Box::new(weak!(self, |this| this.delete_rows())),
        );
        add("copy-cell", Box::new(weak!(self, |this| this.copy_cell())));
        add("copy-rows", Box::new(weak!(self, |this| this.copy_rows())));
        let open_uri = gio::SimpleAction::new("open-uri", Some(glib::VariantTy::STRING));
        open_uri.connect_activate(weak!(self, |this, _, v| {
            if let Some(uri) = v.and_then(|v| v.get::<String>()) {
                this.launch_uri(&uri);
            }
        }));
        self.win.add_action(&open_uri);
        add(
            "open-link",
            Box::new(weak!(self, |this| {
                if let Some((id, col)) = this.active.get() {
                    this.open_link(id, col);
                }
            })),
        );
        add(
            "show-all-columns",
            Box::new(weak!(self, |this| {
                for c in this.columns.borrow().iter() {
                    c.set_visible(true);
                }
                this.update_chrome();
                this.fit_columns();
            })),
        );
        add(
            "clear-filters",
            Box::new(weak!(self, |this| {
                this.query.borrow_mut().filters.clear();
                this.search_entry.set_text("");
                this.run_query();
            })),
        );
        add(
            "shortcuts",
            Box::new(weak!(self, |this| shortcuts::dialog().present(Some(&this.win)))),
        );
        add(
            "about",
            Box::new(weak!(self, |this| about_dialog().present(Some(&this.win)))),
        );

        // Per-column actions (from header menus), parameterised by column index.
        let add_col = |name: &str, f: Box<dyn Fn(usize)>| {
            let a = gio::SimpleAction::new(name, Some(glib::VariantTy::INT32));
            a.connect_activate(move |_, p| {
                if let Some(col) = p.and_then(|p| p.get::<i32>()) {
                    f(col as usize)
                }
            });
            win.add_action(&a);
        };
        add_col(
            "sort-asc",
            Box::new(weak!(self, |this, col| this.sort_by(col, false))),
        );
        add_col(
            "sort-desc",
            Box::new(weak!(self, |this, col| this.sort_by(col, true))),
        );
        add_col(
            "filter-col",
            Box::new(weak!(self, |this, col| this.filter_dialog(col))),
        );
        add_col(
            "hide-col",
            Box::new(weak!(self, |this, col| {
                if let Some(c) = this.columns.borrow().get(col) {
                    c.set_visible(false);
                }
                this.update_chrome();
                this.fit_columns();
            })),
        );
        add_col(
            "stats-col",
            Box::new(weak!(self, |this, col| {
                this.stats.select(col);
                this.split.set_show_sidebar(true);
            })),
        );

        // Shortcuts that only apply while the grid has focus (so they don't
        // fight text entries for Ctrl+C, Delete, Ctrl+Z…).
        let sc = gtk::ShortcutController::new();
        for (trigger, action) in [
            ("F2", "win.edit-cell"),
            ("Delete", "win.delete-rows"),
            ("KP_Delete", "win.delete-rows"),
            ("<Control>Return", "win.insert-row"),
            ("<Control>KP_Enter", "win.insert-row"),
            ("<Control>c", "win.copy-cell"),
            ("<Control><Shift>c", "win.copy-rows"),
            ("<Alt>Return", "win.open-link"),
            ("<Alt>KP_Enter", "win.open-link"),
            ("<Control>z", "win.undo"),
            ("<Control><Shift>z", "win.redo"),
            ("<Control>y", "win.redo"),
        ] {
            sc.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        self.column_view.add_controller(sc);
    }

    fn setup_signals(&self) {
        // Search (SearchEntry already debounces search-changed).
        self.search_entry
            .connect_search_changed(weak!(self, |this, e| {
                let text = e.text().to_string();
                if this.query.borrow().search != text {
                    this.query.borrow_mut().search = text;
                    this.run_query();
                }
            }));
        self.search_bar.set_key_capture_widget(Some(&self.win));

        // Column header clicks: GTK's ColumnViewSorter tracks which header was
        // clicked; we do the actual sorting ourselves off-thread.
        if let Some(sorter) = self.column_view.sorter() {
            sorter.connect_changed(weak!(self, |this, s, _| {
                let s = s.downcast_ref::<gtk::ColumnViewSorter>().unwrap();
                let sort = s.primary_sort_column().and_then(|col| {
                    let desc = s.primary_sort_order() == gtk::SortType::Descending;
                    if col == this.gutter {
                        return Some((SortCol::Document, desc));
                    }
                    let idx = this.columns.borrow().iter().position(|c| *c == col)?;
                    Some((SortCol::Column(idx), desc))
                });
                if this.query.borrow().sort != sort {
                    this.query.borrow_mut().sort = sort;
                    this.run_query();
                }
            }));
        }

        // Double-click / Enter on a row edits the focused cell.
        self.column_view
            .connect_activate(weak!(self, |this, _, pos| {
                let col = this.active.get().map_or(0, |(_, c)| c);
                if let Some(id) = this.model.id_at(pos) {
                    this.begin_edit(id, col);
                }
            }));

        // Keyboard row moves (Up/Down/Page keys) move the active cell's row.
        self.selection
            .connect_selection_changed(weak!(self, |this, sel, _, _| {
                let set = sel.selection();
                if set.size() != 1 {
                    return;
                }
                let Some(id) = this.model.id_at(set.minimum()) else {
                    return;
                };
                let col = this.active.get().map_or(0, |(_, c)| c);
                if this.active.get() != Some((id, col)) {
                    this.set_active(Some((id, col)));
                }
            }));

        // Left/Right move the active column (capture phase: the list would
        // otherwise swallow them).
        let arrows = gtk::EventControllerKey::new();
        arrows.set_propagation_phase(gtk::PropagationPhase::Capture);
        arrows.connect_key_pressed(weak!(
            self,
            glib::Propagation::Proceed,
            |this, _, key, _, mods| {
                if this.editor.is_visible() || !mods.is_empty() {
                    return glib::Propagation::Proceed;
                }
                let step = match key {
                    gdk::Key::Left | gdk::Key::KP_Left => -1,
                    gdk::Key::Right | gdk::Key::KP_Right => 1,
                    _ => return glib::Propagation::Proceed,
                };
                this.move_active_col(step);
                glib::Propagation::Stop
            }
        ));
        self.column_view.add_controller(arrows);

        // Stats sidebar refreshes.
        self.split
            .connect_show_sidebar_notify(weak!(self, |this, s| {
                if s.shows_sidebar() {
                    if let Some((_, col)) = this.active.get() {
                        this.stats.select(col);
                    }
                    this.refresh_stats();
                }
            }));
        self.stats
            .picker
            .connect_selected_notify(weak!(self, |this, _| this.refresh_stats()));

        // Cell editor.
        self.editor_entry
            .connect_activate(weak!(self, |this, _| this.commit_edit(None)));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(weak!(
            self,
            glib::Propagation::Proceed,
            |this, _, key, _, mods| {
                let next = match key {
                    gdk::Key::Tab if mods.is_empty() => 1,
                    gdk::Key::ISO_Left_Tab | gdk::Key::Tab => -1,
                    _ => return glib::Propagation::Proceed,
                };
                this.commit_edit(Some(next));
                glib::Propagation::Stop
            }
        ));
        self.editor_entry.add_controller(keys);
        self.editor.connect_closed(weak!(self, |this, _| {
            this.editing.set(None);
            // Give focus back to the grid without moving the selection.
            this.column_view.grab_focus();
        }));

        // Drag and drop files onto the window.
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(weak!(self, |this, _, value, _, _| {
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            for f in files.files() {
                this.open_file(&f);
            }
            true
        }));
        self.win.add_controller(drop);

        // Unsaved-changes guard.
        self.win
            .connect_close_request(weak!(self, glib::Propagation::Proceed, |this, _| {
                if this.force_close.get() || !this.history.borrow().is_dirty() {
                    return glib::Propagation::Proceed;
                }
                let this2 = this.clone();
                glib::spawn_future_local(async move { this2.confirm_close().await });
                glib::Propagation::Stop
            }));
    }

    // ------------------------------------------------------------------
    // Loading
    // ------------------------------------------------------------------

    fn open_dialog(&self) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            let csv = gtk::FileFilter::new();
            csv.set_name(Some("CSV and TSV files"));
            for p in [
                "*.csv", "*.tsv", "*.tab", "*.psv", "*.txt", "*.CSV", "*.TSV",
            ] {
                csv.add_pattern(p);
            }
            csv.add_mime_type("text/csv");
            csv.add_mime_type("text/tab-separated-values");
            let all = gtk::FileFilter::new();
            all.set_name(Some("All files"));
            all.add_pattern("*");
            filters.append(&csv);
            filters.append(&all);
            let dialog = gtk::FileDialog::builder()
                .title("Open CSV File")
                .filters(&filters)
                .modal(true)
                .build();
            if let Ok(file) = dialog.open_future(Some(&this.win)).await {
                this.open_file(&file);
            }
        });
    }

    /// Load into this window if it's empty, otherwise open a new window.
    pub fn open_file(&self, file: &gio::File) {
        let Some(path) = file.path() else {
            self.toast("Only local files are supported");
            return;
        };
        if self.state.get() == State::Empty {
            self.load(path);
        } else {
            let app = self
                .win
                .application()
                .and_downcast::<adw::Application>()
                .unwrap();
            let w = Window::new(&app);
            w.present();
            w.load(path);
        }
    }

    pub fn load(&self, path: PathBuf) {
        self.state.set(State::Loading);
        self.progress.set_fraction(0.0);
        self.stack.set_visible_child_name("loading");
        let name = display_name(&path);
        self.title.set_title(&name);
        self.title.set_subtitle("Loading…");

        let (tx, rx) = async_channel::bounded::<f64>(4);
        let progress = self.progress.clone();
        glib::spawn_future_local(async move {
            while let Ok(p) = rx.recv().await {
                progress.set_fraction(p);
            }
        });

        let this = self.clone();
        glib::spawn_future_local(async move {
            let p = path.clone();
            let result = gio::spawn_blocking(move || {
                loader::load_path(&p, |f| {
                    let _ = tx.try_send(f);
                })
            })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The loader crashed")));
            match result {
                Ok(store) => this.finish_load(store),
                Err(e) => {
                    this.state.set(State::Empty);
                    this.stack.set_visible_child_name("empty");
                    this.update_chrome();
                    this.toast(&format!("Couldn't open {name}: {e:#}"));
                }
            }
        });
    }

    fn finish_load(&self, store: Store) {
        let view = store.order().to_vec();
        *self.store.write().unwrap() = store;
        self.build_columns();
        self.model.set_view(view);
        self.state.set(State::Loaded);
        self.stack.set_visible_child_name("table");
        // Wrap mode sizes the fill column from the view width, known once shown.
        let this = self.clone();
        glib::idle_add_local_once(move || this.fit_columns());
        self.update_chrome();
        self.column_view.grab_focus();
        if let Some(path) = &self.store.read().unwrap().path {
            gtk::RecentManager::default().add_item(&gio::File::for_path(path).uri());
        }
    }

    fn build_columns(&self) {
        let store = self.store.read().unwrap();
        // Width estimate from the header and a sample of rows.
        let sample: Vec<u32> = store.order().iter().take(300).copied().collect();
        let mut cols = Vec::with_capacity(store.n_cols());
        // The widest text column soaks up spare horizontal space.
        let mut widest_text: Option<(i32, usize)> = None;
        for (i, meta) in store.columns.iter().enumerate() {
            let chars = sample
                .iter()
                .map(|&id| store.cell(id, i).chars().count())
                .chain([meta.name.chars().count() + 3])
                .max()
                .unwrap_or(8)
                .clamp(5, 40);
            let width = (chars as i32) * 8 + 28;
            if !meta.ty.right_aligned() && widest_text.is_none_or(|(w, _)| width > w) {
                widest_text = Some((width, i));
            }
            let col = gtk::ColumnViewColumn::builder()
                .title(&meta.name)
                .factory(&self.cell_factory(i, meta.ty.right_aligned()))
                .sorter(&noop_sorter())
                .header_menu(&column_menu(i, meta.ty.is_ordinal()))
                .resizable(true)
                .fixed_width(width)
                .id(i.to_string())
                .build();
            self.column_view.append_column(&col);
            cols.push(col);
        }
        self.fill_col
            .set(widest_text.map(|(_, i)| (i, cols[i].fixed_width())));
        let digits = store.n_rows().max(1).to_string().len() as i32;
        self.gutter.set_fixed_width(digits.max(3) * 9 + 24);
        let names: Vec<&str> = store.columns.iter().map(|c| c.name.as_str()).collect();
        self.stats.set_columns(&names);
        *self.columns.borrow_mut() = cols;
    }

    fn cell_factory(&self, col: usize, numeric: bool) -> gtk::SignalListItemFactory {
        let wrap = self.wrap.get();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(weak!(self, |this, _, obj| {
            let cell = obj.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let classes = if numeric {
                vec!["cell", "numeric"]
            } else {
                vec!["cell"]
            };
            let xalign = if numeric { 1.0 } else { 0.0 };
            // Inscription is the fast single-line cell; wrapping needs a Label,
            // which sizes its height to the text.
            let widget: gtk::Widget = if wrap {
                gtk::Label::builder()
                    .xalign(xalign)
                    .yalign(0.0)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .lines(WRAP_MAX_LINES)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(classes)
                    .build()
                    .upcast()
            } else {
                gtk::Inscription::builder()
                    .xalign(xalign)
                    .text_overflow(gtk::InscriptionOverflow::EllipsizeEnd)
                    .css_classes(classes)
                    .build()
                    .upcast()
            };
            // Clicking a cell makes it active (without claiming the event, so
            // row selection still happens). Ctrl+click on a link opens it.
            let click = gtk::GestureClick::new();
            click.connect_pressed(weak!(this, |this, g, _, x, y| {
                let Some(w) = g.widget() else { return };
                let Some((col, id)) = cell_data(&w) else {
                    return;
                };
                this.set_active(Some((id, col)));
                let ctrl = g
                    .current_event_state()
                    .contains(gdk::ModifierType::CONTROL_MASK);
                if !ctrl {
                    return;
                }
                let links = cell_links(&w);
                let opened = match link_at(&w, &links, x, y) {
                    Some(uri) => {
                        this.launch_uri(&uri);
                        true
                    }
                    None => this.open_links(&w, &links, Some((x, y))),
                };
                if opened {
                    // Don't let the list treat it as a Ctrl+click selection toggle.
                    g.set_state(gtk::EventSequenceState::Claimed);
                }
            }));
            widget.add_controller(click);
            cell.set_child(Some(&widget));
        }));
        factory.connect_unbind(weak!(self, |this, _, obj| {
            let cell = obj.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let Some(widget) = cell.child() else { return };
            if let Some(key) = cell_data(&widget).map(|(c, id)| (id, c)) {
                let mut bound = this.bound.borrow_mut();
                if bound.get(&key) == Some(&widget) {
                    bound.remove(&key);
                }
            }
        }));
        factory.connect_bind(weak!(self, |this, _, obj| {
            let cell = obj.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let Some(item) = cell.item().and_downcast::<RowItem>() else {
                return;
            };
            let Some(widget) = cell.child() else { return };
            let id = item.id();
            let store = this.store.read().unwrap();
            let text = store.cell(id, col);
            let mut links = Vec::new();
            if text.trim().is_empty() {
                set_cell_text(&widget, "—");
                widget.add_css_class("empty");
                widget.set_tooltip_text(None);
            } else {
                widget.remove_css_class("empty");
                let multiline = text.contains(['\n', '\r']);
                let shown = if wrap {
                    text.replace("\r\n", "\n")
                } else if multiline {
                    text.replace("\r\n", " ⏎ ").replace(['\n', '\r'], " ⏎ ")
                } else {
                    text.to_string()
                };
                links = find_links(&shown);
                set_cell_text(&widget, &shown);
                let long = if wrap {
                    text.len() > 400
                } else {
                    multiline || text.len() > 48
                };
                let hint = match links.len() {
                    0 => None,
                    1 => Some("Ctrl+click to open"),
                    _ => Some("Ctrl+click a link to open it"),
                };
                let tooltip = match (hint, long) {
                    (Some(h), true) => Some(format!("{text}\n\n{h}")),
                    (Some(h), false) => Some(h.to_string()),
                    (None, true) => Some(text.to_string()),
                    (None, false) => None,
                };
                widget.set_tooltip_text(tooltip.as_deref());
            }
            widget.set_cursor_from_name((!links.is_empty()).then_some("pointer"));
            set_link_attrs(&widget, &links, &this.link_probe.color());
            // SAFETY: we only ever store and read `Vec<Link>` under this key.
            unsafe { widget.set_data(LINKS_KEY, links) };
            widget.set_css_classes_toggle("edited", store.is_edited(id, col));
            widget.set_css_classes_toggle("active", this.active.get() == Some((id, col)));
            // SAFETY: we only ever store and read `(usize, u32)` under this key.
            unsafe { widget.set_data(CELL_KEY, (col, id)) };
            this.bound.borrow_mut().insert((id, col), widget);
        }));
        factory
    }

    /// Switch every column between single-line and wrapped cells.
    fn set_wrap(&self, on: bool) {
        if self.wrap.replace(on) == on {
            return;
        }
        if self.state.get() != State::Loaded {
            return;
        }
        let numeric: Vec<bool> = {
            let s = self.store.read().unwrap();
            s.columns.iter().map(|c| c.ty.right_aligned()).collect()
        };
        self.bound.borrow_mut().clear();
        for (i, c) in self.columns.borrow().iter().enumerate() {
            c.set_factory(Some(&self.cell_factory(i, numeric[i])));
        }
        self.fit_columns();
    }

    /// Let the fill column take the spare width. Normally that's `expand`, but
    /// ColumnView measures row heights at a column's fixed width, not its
    /// expanded one, so wrapped rows would get phantom lines. When wrapping,
    /// give the fill column an explicit width that fills the view instead.
    fn fit_columns(&self) {
        let Some((i, base)) = self.fill_col.get() else {
            return;
        };
        let cols = self.columns.borrow();
        let Some(col) = cols.get(i) else { return };
        if !self.wrap.get() {
            if !col.expands() {
                col.set_fixed_width(base);
                col.set_expand(true);
            }
            return;
        }
        col.set_expand(false);
        let view = self
            .column_view
            .hadjustment()
            .map_or(0, |h| h.page_size() as i32);
        let others: i32 = cols
            .iter()
            .enumerate()
            .filter(|(j, c)| *j != i && c.is_visible())
            .map(|(_, c)| c.fixed_width().max(0))
            .sum();
        let width = (view - others - self.gutter.fixed_width() - 2).max(base);
        if col.fixed_width() != width {
            col.set_fixed_width(width);
        }
    }

    /// Alt+Enter: open the active cell's link, or offer a choice of links.
    fn open_link(&self, id: u32, col: usize) {
        let Some(w) = self.bound.borrow().get(&(id, col)).cloned() else {
            return;
        };
        let links = cell_links(&w);
        if !self.open_links(&w, &links, None) {
            self.toast("No link in this cell");
        }
    }

    /// Open the only link in a cell, or pop up a menu when there are several.
    /// The menu points at `at` (cell coordinates) or else at the cell's text.
    /// Returns false if the cell has no links.
    fn open_links(&self, cell: &gtk::Widget, links: &[Link], at: Option<(f64, f64)>) -> bool {
        let mut uris: Vec<&str> = Vec::new();
        for l in links {
            if !uris.contains(&l.uri.as_str()) {
                uris.push(&l.uri);
            }
        }
        match uris.as_slice() {
            [] => false,
            [uri] => {
                self.launch_uri(uri);
                true
            }
            _ => {
                let menu = gio::Menu::new();
                for uri in uris {
                    let shown = uri.strip_prefix("mailto:").unwrap_or(uri);
                    // Menu labels treat "_" as a mnemonic marker.
                    let item = gio::MenuItem::new(Some(&shown.replace('_', "__")), None);
                    item.set_action_and_target_value(Some("win.open-uri"), Some(&uri.to_variant()));
                    menu.append_item(&item);
                }
                self.link_menu.set_menu_model(Some(&menu));
                let rect = cell.compute_bounds(&self.column_view).map(|b| {
                    let (x, w) = match at {
                        Some((x, _)) => (b.x() + x as f32, 1.0),
                        None => {
                            // Point at the text, not the middle of a wide cell.
                            let text = cell_text(cell);
                            let tw = cell.create_pango_layout(Some(&text)).pixel_size().0;
                            (b.x(), b.width().min(tw as f32 + 20.0))
                        }
                    };
                    gdk::Rectangle::new(x as i32, b.y() as i32, w as i32, b.height() as i32)
                });
                self.link_menu.set_pointing_to(rect.as_ref());
                self.link_menu.popup();
                true
            }
        }
    }

    fn launch_uri(&self, uri: &str) {
        let this = self.clone();
        gtk::UriLauncher::new(uri).launch(Some(&self.win), gio::Cancellable::NONE, move |result| {
            if let Err(e) = result
                && !e.matches(gtk::DialogError::Dismissed)
            {
                this.toast(&format!("Couldn't open link: {e}"));
            }
        });
    }

    /// Re-apply link colours to the visible cells (after a theme change).
    fn recolor_links(&self) {
        let color = self.link_probe.color();
        for w in self.bound.borrow().values() {
            set_link_attrs(w, &cell_links(w), &color);
        }
    }

    // ------------------------------------------------------------------
    // Query: search, filter, sort
    // ------------------------------------------------------------------

    fn run_query(&self) {
        if self.state.get() != State::Loaded {
            return;
        }
        let generation = self.query_gen.get() + 1;
        self.query_gen.set(generation);
        let q = self.query.borrow().clone();
        let store = self.store.clone();
        let this = self.clone();
        self.refresh_chips();
        glib::spawn_future_local(async move {
            let Ok(view) =
                gio::spawn_blocking(move || query::run(&store.read().unwrap(), &q)).await
            else {
                return;
            };
            if this.query_gen.get() == generation {
                this.model.set_view(view);
                this.update_chrome();
                this.refresh_stats();
            }
        });
    }

    fn sort_by(&self, col: usize, desc: bool) {
        if let Some(c) = self.columns.borrow().get(col) {
            let dir = if desc {
                gtk::SortType::Descending
            } else {
                gtk::SortType::Ascending
            };
            self.column_view.sort_by_column(Some(c), dir);
        }
    }

    fn filter_dialog(&self, col: usize) {
        let (name, ty) = {
            let s = self.store.read().unwrap();
            let Some(m) = s.columns.get(col) else { return };
            (m.name.clone(), m.ty)
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            match filter_dialog::ask(&this.win, col, &name, ty).await {
                Ok(Some(f)) => {
                    let mut q = this.query.borrow_mut();
                    q.filters.retain(|x| x.col != col);
                    q.filters.push(f);
                    drop(q);
                    this.run_query();
                }
                Ok(None) => {}
                Err(msg) => this.toast(&msg),
            }
        });
    }

    fn refresh_chips(&self) {
        while let Some(c) = self.chips.first_child() {
            self.chips.remove(&c);
        }
        let q = self.query.borrow();
        for (i, f) in q.filters.iter().enumerate() {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            content.append(&gtk::Label::new(Some(&f.label)));
            content.append(&gtk::Image::from_icon_name("window-close-symbolic"));
            let chip = gtk::Button::builder()
                .child(&content)
                .tooltip_text("Remove filter")
                .css_classes(["filter-chip"])
                .build();
            chip.connect_clicked(weak!(self, |this, _| {
                let mut q = this.query.borrow_mut();
                if i < q.filters.len() {
                    q.filters.remove(i);
                }
                drop(q);
                this.run_query();
            }));
            self.chips.append(&chip);
        }
        if q.filters.len() > 1 {
            let clear = gtk::Button::builder()
                .label("Clear All")
                .action_name("win.clear-filters")
                .css_classes(["flat", "small-button"])
                .build();
            self.chips.append(&clear);
        }
        self.chips_revealer.set_reveal_child(!q.filters.is_empty());
    }

    fn refresh_stats(&self) {
        if self.state.get() != State::Loaded || !self.split.shows_sidebar() {
            return;
        }
        let Some(col) = self.stats.selected() else {
            return;
        };
        let generation = self.stats_gen.get() + 1;
        self.stats_gen.set(generation);
        self.stats.show_loading();
        let view = self.model.view();
        let store = self.store.clone();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let Ok(st) =
                gio::spawn_blocking(move || stats::compute(&store.read().unwrap(), &view, col))
                    .await
            else {
                return;
            };
            if this.stats_gen.get() == generation {
                this.stats.show(&st);
            }
        });
    }

    // ------------------------------------------------------------------
    // Editing
    // ------------------------------------------------------------------

    /// Rebind one row after its content changed, keeping its selection.
    fn refresh_row(&self, id: u32) {
        let Some(pos) = self.model.position_of(id) else {
            return;
        };
        let selected = self.selection.is_selected(pos);
        self.model.refresh_id(id);
        if selected {
            self.selection.select_item(pos, false);
        }
    }

    fn set_active(&self, cell: Option<(u32, usize)>) {
        let old = self.active.replace(cell);
        if old == cell {
            return;
        }
        {
            let bound = self.bound.borrow();
            if let Some(w) = old.and_then(|o| bound.get(&o)) {
                w.remove_css_class("active");
            }
            if let Some(w) = cell.and_then(|c| bound.get(&c)) {
                w.add_css_class("active");
            }
        }
        self.update_position();
        if let Some((_, col)) = cell
            && self.split.shows_sidebar()
        {
            self.stats.select(col);
        }
    }

    /// Move the active cell left/right through visible columns, in on-screen order.
    fn move_active_col(&self, step: i32) {
        let cols = self.columns.borrow();
        let visual: Vec<usize> = self
            .column_view
            .columns()
            .iter::<gtk::ColumnViewColumn>()
            .filter_map(Result::ok)
            .filter(|c| c.is_visible())
            .filter_map(|c| cols.iter().position(|x| *x == c))
            .collect();
        let Some((id, col)) = self.active.get().or_else(|| {
            let sel = self.selection.selection();
            let id = self
                .model
                .id_at(if sel.is_empty() { 0 } else { sel.minimum() })?;
            Some((id, visual.first().copied()?))
        }) else {
            return;
        };
        let i = visual.iter().position(|&c| c == col).unwrap_or(0) as i32;
        let Some(&next) = visual.get((i + step).clamp(0, visual.len() as i32 - 1) as usize) else {
            return;
        };
        self.set_active(Some((id, next)));
        if let Some(pos) = self.model.position_of(id) {
            self.column_view
                .scroll_to(pos, Some(&cols[next]), gtk::ListScrollFlags::empty(), None);
        }
    }

    fn edit_active(&self) {
        if let Some((id, col)) = self.active.get() {
            self.begin_edit(id, col);
        } else if let Some(id) = self.model.id_at(0) {
            self.begin_edit(id, 0);
        }
    }

    fn begin_edit(&self, id: u32, col: usize) {
        if self.state.get() != State::Loaded {
            return;
        }
        let Some(pos) = self.model.position_of(id) else {
            return;
        };
        let Some(column) = self.columns.borrow().get(col).cloned() else {
            return;
        };
        if !column.is_visible() {
            return;
        }
        self.set_active(Some((id, col)));
        self.column_view.scroll_to(
            pos,
            Some(&column),
            gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
            None,
        );
        self.editing.set(Some((id, col)));
        let (value, name) = {
            let s = self.store.read().unwrap();
            (s.cell(id, col).to_string(), s.columns[col].name.clone())
        };
        self.editor_label.set_label(&name);
        self.editor_entry.set_text(&value);

        // The scrolled-to cell may not be laid out yet: wait (a few frames at
        // most) until its widget is bound and allocated, then point at it.
        let this = self.clone();
        let frames = Cell::new(0);
        self.column_view.add_tick_callback(move |_, _| {
            if this.editing.get() != Some((id, col)) {
                return glib::ControlFlow::Break;
            }
            frames.set(frames.get() + 1);
            let rect = this
                .bound
                .borrow()
                .get(&(id, col))
                .filter(|w| w.is_mapped() && w.width() > 0)
                .and_then(|w| w.compute_bounds(&this.column_view))
                .map(|b| {
                    gdk::Rectangle::new(
                        b.x() as i32,
                        b.y() as i32,
                        b.width() as i32,
                        b.height() as i32,
                    )
                });
            if rect.is_none() && frames.get() < 10 {
                return glib::ControlFlow::Continue;
            }
            this.editor.set_pointing_to(rect.as_ref());
            this.editor.popup();
            this.editor_entry.grab_focus();
            glib::ControlFlow::Break
        });
    }

    /// Commit the editor; `advance` moves to the next (+1) or previous (-1) column.
    fn commit_edit(&self, advance: Option<i32>) {
        let Some((id, col)) = self.editing.take() else {
            return;
        };
        let new = self.editor_entry.text().to_string();
        let changed = {
            let mut s = self.store.write().unwrap();
            if s.cell(id, col) != new {
                let old = s.set_cell(id, col, &new);
                Some(Command::EditCell { id, col, old, new })
            } else {
                None
            }
        };
        if let Some(cmd) = changed {
            self.history.borrow_mut().push(cmd);
            self.refresh_row(id);
            self.update_chrome();
            self.refresh_stats();
        }
        self.editor.popdown();
        if let Some(step) = advance {
            let n = self.columns.borrow().len() as i32;
            let next = col as i32 + step;
            if (0..n).contains(&next) {
                self.begin_edit(id, next as usize);
            }
        }
    }

    fn insert_row(&self) {
        if self.state.get() != State::Loaded {
            return;
        }
        let anchor = self.active.get().map(|(id, _)| id).or_else(|| {
            let sel = self.selection.selection();
            (!sel.is_empty())
                .then(|| self.model.id_at(sel.maximum()))
                .flatten()
        });
        let col = self.active.get().map_or(0, |(_, c)| c);
        let (view_pos, ids) = {
            let mut s = self.store.write().unwrap();
            let (doc_pos, view_pos) =
                match anchor.and_then(|a| Some((a, self.model.position_of(a)?))) {
                    Some((a, vp)) => (s.position_of(a).map_or(s.n_rows(), |p| p + 1), vp + 1),
                    None => (s.n_rows(), self.model.len() as u32),
                };
            let ids = s.insert_new_rows(doc_pos, 1);
            self.history.borrow_mut().push(Command::InsertRows {
                pos: doc_pos,
                ids: ids.clone(),
            });
            (view_pos, ids)
        };
        self.model.insert(view_pos, &ids);
        self.update_chrome();
        self.begin_edit(ids[0], col);
    }

    fn selected_positions(&self) -> Vec<u32> {
        let sel = self.selection.selection();
        (0..sel.size() as u32).map(|i| sel.nth(i)).collect()
    }

    fn delete_rows(&self) {
        if self.state.get() != State::Loaded {
            return;
        }
        let mut positions = self.selected_positions();
        if positions.is_empty()
            && let Some(p) = self
                .active
                .get()
                .and_then(|(id, _)| self.model.position_of(id))
        {
            positions.push(p);
        }
        if positions.is_empty() {
            return;
        }
        let ids: HashSet<u32> = self.model.ids_at(&positions).into_iter().collect();
        let removed = self.store.write().unwrap().remove_ids(&ids);
        let n = removed.len();
        self.history
            .borrow_mut()
            .push(Command::DeleteRows { removed });
        self.model.remove_positions(&positions);
        // Keep the cursor where the deleted rows were.
        let first = positions.iter().copied().min().unwrap_or(0);
        let col = self.active.get().map(|(_, c)| c);
        self.set_active(None);
        let len = self.model.len() as u32;
        if len > 0 {
            let pos = first.min(len - 1);
            self.selection.select_item(pos, true);
            if let (Some(id), Some(col)) = (self.model.id_at(pos), col) {
                self.set_active(Some((id, col)));
            }
            self.column_view
                .scroll_to(pos, None, gtk::ListScrollFlags::FOCUS, None);
        }
        self.update_chrome();
        self.refresh_stats();
        let toast = adw::Toast::builder()
            .title(if n == 1 {
                "Deleted 1 row".to_string()
            } else {
                format!("Deleted {} rows", format::int(n))
            })
            .button_label("Undo")
            .action_name("win.undo")
            .build();
        self.toasts.add_toast(toast);
    }

    fn undo_redo(&self, undo: bool) {
        let effect = {
            let mut s = self.store.write().unwrap();
            let mut h = self.history.borrow_mut();
            if undo { h.undo(&mut s) } else { h.redo(&mut s) }
        };
        match effect {
            Some(Effect::CellChanged { id }) => {
                self.refresh_row(id);
                self.refresh_stats();
            }
            Some(Effect::RowsChanged) => self.run_query(),
            None => return,
        }
        self.update_chrome();
    }

    fn copy_cell(&self) {
        let Some((id, col)) = self.active.get() else {
            return;
        };
        let text = self.store.read().unwrap().cell(id, col).to_string();
        self.win.clipboard().set_text(&text);
        self.toast("Copied cell");
    }

    fn copy_rows(&self) {
        let positions = self.selected_positions();
        if positions.is_empty() {
            return;
        }
        let s = self.store.read().unwrap();
        let clean = |v: &str| v.replace(['\t', '\n', '\r'], " ");
        let mut out = s
            .columns
            .iter()
            .map(|c| clean(&c.name))
            .collect::<Vec<_>>()
            .join("\t");
        for id in self.model.ids_at(&positions) {
            out.push('\n');
            out.push_str(
                &(0..s.n_cols())
                    .map(|c| clean(s.cell(id, c)))
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        self.win.clipboard().set_text(&out);
        let n = positions.len();
        self.toast(&if n == 1 {
            "Copied 1 row".into()
        } else {
            format!("Copied {} rows", format::int(n))
        });
    }

    // ------------------------------------------------------------------
    // Saving
    // ------------------------------------------------------------------

    fn save(&self, save_as: bool) {
        if self.state.get() != State::Loaded {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            this.save_async(save_as).await;
        });
    }

    async fn save_async(&self, save_as: bool) -> bool {
        let current = self.store.read().unwrap().path.clone();
        let path = match (&current, save_as) {
            (Some(p), false) => p.clone(),
            _ => {
                let mut b = gtk::FileDialog::builder().title("Save As").modal(true);
                if let Some(p) = &current {
                    b = b.initial_name(display_name(p));
                    if let Some(dir) = p.parent() {
                        b = b.initial_folder(&gio::File::for_path(dir));
                    }
                }
                let Ok(file) = b.build().save_future(Some(&self.win)).await else {
                    return false;
                };
                let Some(p) = file.path() else { return false };
                // "Save As" always writes UTF-8: the escape hatch for legacy encodings.
                self.store.write().unwrap().dialect.encoding = encoding_rs::UTF_8;
                p
            }
        };
        let store = self.store.clone();
        let p = path.clone();
        let result = gio::spawn_blocking(move || writer::save(&store.read().unwrap(), &p))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The writer crashed")));
        match result {
            Ok(()) => {
                let edited: HashSet<u32> = {
                    let mut s = self.store.write().unwrap();
                    let ids = s.edited.iter().map(|&(id, _)| id).collect();
                    s.mark_saved();
                    s.path = Some(path.clone());
                    ids
                };
                for id in edited {
                    self.refresh_row(id);
                }
                self.history.borrow_mut().mark_saved();
                self.update_chrome();
                self.toast(&format!("Saved {}", display_name(&path)));
                true
            }
            Err(e) => {
                self.toast(&format!("Couldn't save: {e:#}"));
                false
            }
        }
    }

    async fn confirm_close(&self) {
        let name = self
            .store
            .read()
            .unwrap()
            .path
            .as_deref()
            .map(display_name)
            .unwrap_or_default();
        let dialog = adw::AlertDialog::builder()
            .heading("Save Changes?")
            .body(format!(
                "“{name}” has unsaved changes. Changes that aren't saved will be lost."
            ))
            .build();
        dialog.add_responses(&[
            ("cancel", "_Cancel"),
            ("discard", "_Discard"),
            ("save", "_Save"),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let close = match dialog.choose_future(Some(&self.win)).await.as_str() {
            "discard" => true,
            "save" => self.save_async(false).await,
            _ => false,
        };
        if close {
            self.force_close.set(true);
            self.win.close();
        }
    }

    // ------------------------------------------------------------------
    // Chrome: title, actions, status bar
    // ------------------------------------------------------------------

    fn update_chrome(&self) {
        let loaded = self.state.get() == State::Loaded;
        let dirty = self.history.borrow().is_dirty();
        {
            let h = self.history.borrow();
            self.set_enabled("undo", loaded && h.can_undo());
            self.set_enabled("redo", loaded && h.can_redo());
        }
        for a in [
            "save",
            "save-as",
            "find",
            "toggle-stats",
            "insert-row",
            "delete-rows",
            "copy-cell",
            "copy-rows",
            "edit-cell",
        ] {
            self.set_enabled(a, loaded);
        }
        self.set_enabled("save", loaded && dirty);
        self.set_enabled(
            "show-all-columns",
            loaded && self.columns.borrow().iter().any(|c| !c.is_visible()),
        );
        self.set_enabled(
            "clear-filters",
            loaded && self.query.borrow().is_filtering(),
        );
        if !loaded {
            return;
        }
        self.no_results
            .set_visible(self.model.len() == 0 && self.query.borrow().is_filtering());

        let s = self.store.read().unwrap();
        let name = s
            .path
            .as_deref()
            .map(display_name)
            .unwrap_or_else(|| "Untitled".into());
        let title = if dirty {
            format!("• {name}")
        } else {
            name.clone()
        };
        self.title.set_title(&title);
        self.win.set_title(Some(&format!("{name} — CSView")));
        let total = s.n_rows();
        let shown = self.model.len();
        let rows = if shown == total {
            format!("{} rows", format::int(total))
        } else {
            format!("{} of {} rows", format::int(shown), format::int(total))
        };
        let hidden = self
            .columns
            .borrow()
            .iter()
            .filter(|c| !c.is_visible())
            .count();
        let cols = if hidden > 0 {
            format!("{} columns ({hidden} hidden)", s.n_cols())
        } else {
            format!("{} columns", s.n_cols())
        };
        self.title.set_subtitle(&format!("{rows} · {cols}"));
        let header = if s.dialect.has_header {
            ""
        } else {
            " · No header row"
        };
        self.dialect_label
            .set_label(&format!("{}{header}", s.dialect.describe()));
        drop(s);
        self.update_position();
    }

    fn update_position(&self) {
        let text = match self.active.get() {
            Some((id, col)) => {
                let s = self.store.read().unwrap();
                let row = if id < s.loaded_rows {
                    format!("Row {}", format::int(id as usize + 1))
                } else {
                    "New row".into()
                };
                match s.columns.get(col) {
                    Some(c) => format!("{row} · {} · {}", c.name, c.ty.label()),
                    None => row,
                }
            }
            None => String::new(),
        };
        self.position_label.set_label(&text);
    }

    fn set_enabled(&self, action: &str, enabled: bool) {
        if let Some(a) = self
            .win
            .lookup_action(action)
            .and_downcast::<gio::SimpleAction>()
        {
            a.set_enabled(enabled);
        }
    }

    fn toast(&self, msg: &str) {
        self.toasts.add_toast(
            adw::Toast::builder()
                .title(glib::markup_escape_text(msg))
                .timeout(3)
                .build(),
        );
    }
}

const WRAP_MAX_LINES: i32 = 8;

/// Read the `(column, row id)` stashed on a cell widget. Accepts either the
/// cell's content widget or the ColumnView cell widget that wraps it.
fn cell_data(w: &gtk::Widget) -> Option<(usize, u32)> {
    // SAFETY: only `(usize, u32)` is ever stored under CELL_KEY.
    let read = |w: &gtk::Widget| unsafe { w.data::<(usize, u32)>(CELL_KEY).map(|p| *p.as_ref()) };
    read(w).or_else(|| w.first_child().and_then(|c| read(&c)))
}

/// The links found when the cell was bound.
fn cell_links(w: &gtk::Widget) -> Vec<Link> {
    // SAFETY: only `Vec<Link>` is ever stored under LINKS_KEY.
    unsafe { w.data::<Vec<Link>>(LINKS_KEY).map(|p| p.as_ref().clone()) }.unwrap_or_default()
}

/// Underline and colour each link span of a cell's text.
fn set_link_attrs(w: &gtk::Widget, links: &[Link], color: &gdk::RGBA) {
    let attrs = (!links.is_empty()).then(|| {
        let list = gtk::pango::AttrList::new();
        let c = |v: f32| (v.clamp(0.0, 1.0) * 65535.0) as u16;
        for l in links {
            let (start, end) = (l.range.start as u32, l.range.end as u32);
            let mut u = gtk::pango::AttrInt::new_underline(gtk::pango::Underline::Single);
            u.set_start_index(start);
            u.set_end_index(end);
            list.insert(u);
            let mut f = gtk::pango::AttrColor::new_foreground(
                c(color.red()),
                c(color.green()),
                c(color.blue()),
            );
            f.set_start_index(start);
            f.set_end_index(end);
            list.insert(f);
        }
        list
    });
    if let Some(l) = w.downcast_ref::<gtk::Inscription>() {
        l.set_attributes(attrs.as_ref());
    } else if let Some(l) = w.downcast_ref::<gtk::Label>() {
        l.set_attributes(attrs.as_ref());
    }
}

/// The link under widget coordinates `(x, y)`, if any.
fn link_at(w: &gtk::Widget, links: &[Link], x: f64, y: f64) -> Option<String> {
    if links.is_empty() {
        return None;
    }
    let scale = gtk::pango::SCALE as f64;
    let (layout, ox, oy) = if let Some(l) = w.downcast_ref::<gtk::Label>() {
        let (ox, oy) = l.layout_offsets();
        (l.layout(), ox as f64, oy as f64)
    } else {
        // Inscription doesn't expose its layout: rebuild an equivalent one
        // (same text and font) and place it the way Inscription does.
        let l = w.downcast_ref::<gtk::Inscription>()?;
        let layout = w.create_pango_layout(l.text().as_deref());
        let (lw, lh) = layout.pixel_size();
        let ox = (l.xalign() as f64 * (w.width() - lw) as f64).max(0.0);
        let oy = (l.yalign() as f64 * (w.height() - lh) as f64).max(0.0);
        (layout, ox, oy)
    };
    let (inside, index, _) =
        layout.xy_to_index(((x - ox) * scale) as i32, ((y - oy) * scale) as i32);
    let index = index as usize;
    inside
        .then(|| links.iter().find(|l| l.range.contains(&index)))
        .flatten()
        .map(|l| l.uri.clone())
}

fn cell_text(w: &gtk::Widget) -> String {
    if let Some(l) = w.downcast_ref::<gtk::Inscription>() {
        l.text().map(|t| t.to_string()).unwrap_or_default()
    } else if let Some(l) = w.downcast_ref::<gtk::Label>() {
        l.text().to_string()
    } else {
        String::new()
    }
}

fn set_cell_text(w: &gtk::Widget, text: &str) {
    if let Some(l) = w.downcast_ref::<gtk::Inscription>() {
        l.set_text(Some(text));
    } else if let Some(l) = w.downcast_ref::<gtk::Label>() {
        l.set_text(text);
    }
}

/// Current value of the app-wide "app.wrap" toggle.
fn app_wrap_state(app: &adw::Application) -> bool {
    app.action_state("wrap")
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false)
}

trait ToggleClass {
    fn set_css_classes_toggle(&self, class: &str, on: bool);
}

impl ToggleClass for gtk::Widget {
    fn set_css_classes_toggle(&self, class: &str, on: bool) {
        if on {
            self.add_css_class(class);
        } else {
            self.remove_css_class(class);
        }
    }
}

fn display_name(p: &std::path::Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn noop_sorter() -> gtk::CustomSorter {
    gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal)
}

fn column_menu(col: usize, ordinal: bool) -> gio::Menu {
    let item = |label: &str, action: &str| {
        let i = gio::MenuItem::new(Some(label), None);
        i.set_action_and_target_value(Some(action), Some(&(col as i32).to_variant()));
        i
    };
    let menu = gio::Menu::new();
    let sort = gio::Menu::new();
    let (asc, desc) = if ordinal {
        ("Sort Smallest First", "Sort Largest First")
    } else {
        ("Sort A → Z", "Sort Z → A")
    };
    sort.append_item(&item(asc, "win.sort-asc"));
    sort.append_item(&item(desc, "win.sort-desc"));
    menu.append_section(None, &sort);
    let more = gio::Menu::new();
    more.append_item(&item("Filter…", "win.filter-col"));
    more.append_item(&item("Column Statistics", "win.stats-col"));
    more.append_item(&item("Hide Column", "win.hide-col"));
    menu.append_section(None, &more);
    menu
}

fn primary_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let file = gio::Menu::new();
    file.append(Some("New Window"), Some("app.new-window"));
    file.append(Some("Open…"), Some("win.open"));
    file.append(Some("Save"), Some("win.save"));
    file.append(Some("Save As…"), Some("win.save-as"));
    menu.append_section(None, &file);
    let edit = gio::Menu::new();
    edit.append(Some("Undo"), Some("win.undo"));
    edit.append(Some("Redo"), Some("win.redo"));
    edit.append(Some("Insert Row"), Some("win.insert-row"));
    edit.append(Some("Delete Selected Rows"), Some("win.delete-rows"));
    menu.append_section(None, &edit);
    let view = gio::Menu::new();
    view.append(Some("Wrap Text"), Some("app.wrap"));
    view.append(Some("Show All Columns"), Some("win.show-all-columns"));
    view.append(Some("Clear Search and Filters"), Some("win.clear-filters"));
    menu.append_section(None, &view);
    let help = gio::Menu::new();
    help.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
    help.append(Some("About CSView"), Some("win.about"));
    menu.append_section(None, &help);
    menu
}

fn about_dialog() -> adw::AboutDialog {
    adw::AboutDialog::builder()
        .application_name("CSView")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .comments("A fast, friendly viewer and editor for CSV files.")
        .build()
}
