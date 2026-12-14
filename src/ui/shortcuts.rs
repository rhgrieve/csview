//! Keyboard shortcuts dialog (built by hand: GtkShortcutsWindow is deprecated
//! and AdwShortcutsDialog needs libadwaita 1.8).

use adw::prelude::*;

const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "File",
        &[
            ("Open", "Ctrl O"),
            ("Save", "Ctrl S"),
            ("Save As", "Ctrl Shift S"),
            ("New Window", "Ctrl N"),
            ("Close Window", "Ctrl W"),
        ],
    ),
    (
        "View",
        &[
            ("Search", "Ctrl F"),
            ("Column Statistics", "F9"),
            ("Wrap Text", "Alt Z"),
            ("Select All Rows", "Ctrl A"),
            ("Move Between Cells", "← → ↑ ↓"),
        ],
    ),
    (
        "Editing",
        &[
            ("Edit Cell", "F2"),
            ("Edit Cell", "Enter"),
            ("Insert Row Below", "Ctrl Enter"),
            ("Delete Selected Rows", "Delete"),
            ("Copy Cell", "Ctrl C"),
            ("Copy Selected Rows", "Ctrl Shift C"),
            ("Open Link", "Ctrl Click"),
            ("Open Link in Active Cell", "Alt Enter"),
            ("Undo", "Ctrl Z"),
            ("Redo", "Ctrl Shift Z"),
        ],
    ),
];

pub fn dialog() -> adw::Dialog {
    let page = adw::PreferencesPage::new();
    for (title, items) in GROUPS {
        let group = adw::PreferencesGroup::builder().title(*title).build();
        for (label, keys) in *items {
            let row = adw::ActionRow::builder().title(*label).build();
            let caps = gtk::Box::builder()
                .spacing(4)
                .valign(gtk::Align::Center)
                .build();
            for key in keys.split(' ') {
                caps.append(
                    &gtk::Label::builder()
                        .label(key)
                        .css_classes(["kbd"])
                        .build(),
                );
            }
            row.add_suffix(&caps);
            group.add(&row);
        }
        page.add(&group);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    adw::Dialog::builder()
        .title("Keyboard Shortcuts")
        .content_width(440)
        .content_height(640)
        .child(&view)
        .build()
}
