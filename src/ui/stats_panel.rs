//! The column statistics sidebar.

use adw::prelude::*;
use gtk::glib;

use super::format;
use crate::model::stats::ColumnStats;
use crate::model::types::ColType;

pub struct StatsPanel {
    pub root: gtk::ScrolledWindow,
    pub picker: gtk::DropDown,
    names: gtk::StringList,
    body: gtk::Box,
}

impl StatsPanel {
    pub fn new() -> StatsPanel {
        let names = gtk::StringList::new(&[]);
        let picker = gtk::DropDown::builder()
            .model(&names)
            .enable_search(true)
            .tooltip_text("Column")
            .build();
        picker.set_expression(Some(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            gtk::Expression::NONE,
            "string",
        )));

        let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let outer = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        outer.append(&picker);
        outer.append(&body);

        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&outer)
            .build();
        root.add_css_class("stats-panel");

        StatsPanel {
            root,
            picker,
            names,
            body,
        }
    }

    pub fn set_columns(&self, names: &[&str]) {
        self.names.splice(0, self.names.n_items(), names);
    }

    pub fn selected(&self) -> Option<usize> {
        let i = self.picker.selected();
        (i != gtk::INVALID_LIST_POSITION).then_some(i as usize)
    }

    pub fn select(&self, col: usize) {
        if self.selected() != Some(col) {
            self.picker.set_selected(col as u32);
        }
    }

    pub fn show_loading(&self) {
        self.body.set_opacity(0.5);
    }

    pub fn show(&self, st: &ColumnStats) {
        self.body.set_opacity(1.0);
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }

        // Title + type badge
        let header = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let title = gtk::Label::builder()
            .label(&st.name)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .css_classes(["title-2"])
            .build();
        let badge = gtk::Label::builder()
            .label(st.ty.label())
            .halign(gtk::Align::Start)
            .css_classes(["type-badge", type_class(st.ty)])
            .build();
        header.append(&title);
        header.append(&badge);
        self.body.append(&header);

        let filled = st.rows - st.empty;
        let overview = adw::PreferencesGroup::builder().title("Overview").build();
        overview.add(&stat_row("Rows in view", &format::int(st.rows)));
        overview.add(&stat_row(
            "Empty",
            &format!(
                "{}  ·  {}",
                format::int(st.empty),
                format::percent(st.empty, st.rows)
            ),
        ));
        let distinct = if st.distinct_capped {
            format!("{}+", format::int(st.distinct))
        } else {
            format::int(st.distinct)
        };
        overview.add(&stat_row("Distinct values", &distinct));
        if st.ty == ColType::Text && filled > 0 {
            let len = if st.min_len == st.max_len {
                format!("{} chars", st.min_len)
            } else {
                format!("{}–{} chars", st.min_len, st.max_len)
            };
            overview.add(&stat_row("Length", &len));
        }
        self.body.append(&overview);

        if let Some(n) = &st.numeric {
            let g = adw::PreferencesGroup::builder().title("Numbers").build();
            g.add(&stat_row("Sum", &format::num(n.sum)));
            g.add(&stat_row("Mean", &format::num(n.mean)));
            g.add(&stat_row("Median", &format::num(n.median)));
            g.add(&stat_row("Minimum", &format::num(n.min)));
            g.add(&stat_row("Maximum", &format::num(n.max)));
            self.body.append(&g);
        }

        if let Some((lo, hi)) = &st.range {
            let g = adw::PreferencesGroup::builder().title("Range").build();
            g.add(&stat_row("Earliest", lo));
            g.add(&stat_row("Latest", hi));
            self.body.append(&g);
        }

        if !st.top.is_empty() && st.distinct < st.rows {
            let g = adw::PreferencesGroup::builder()
                .title("Most Common")
                .build();
            let max = st.top[0].1 as f64;
            for (value, count) in &st.top {
                g.add(&top_row(value, *count, max, filled));
            }
            self.body.append(&g);
        } else if filled > 0 && st.distinct == filled {
            let note = gtk::Label::builder()
                .label("Every value in this column is unique.")
                .wrap(true)
                .xalign(0.0)
                .css_classes(["dim-label", "caption"])
                .build();
            self.body.append(&note);
        }
    }
}

fn type_class(t: ColType) -> &'static str {
    match t {
        ColType::Integer | ColType::Float => "type-number",
        ColType::Date | ColType::DateTime => "type-date",
        ColType::Bool => "type-bool",
        ColType::Text => "type-text",
    }
}

fn stat_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    let label = gtk::Label::builder()
        .label(value)
        .selectable(true)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .max_width_chars(18)
        .css_classes(["numeric", "stat-value"])
        .build();
    row.add_suffix(&label);
    row
}

fn top_row(value: &str, count: usize, max: f64, total: usize) -> gtk::ListBoxRow {
    let display = value.replace(['\n', '\r'], " ");
    let name = gtk::Label::builder()
        .label(glib::markup_escape_text(&display).as_str())
        .use_markup(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.0)
        .hexpand(true)
        .tooltip_text(value)
        .build();
    let n = gtk::Label::builder()
        .label(format!(
            "{}  ·  {}",
            format::int(count),
            format::percent(count, total)
        ))
        .css_classes(["dim-label", "numeric", "caption"])
        .build();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&name);
    line.append(&n);
    let bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .value(count as f64 / max.max(1.0))
        .css_classes(["top-bar"])
        .build();
    let b = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    b.append(&line);
    b.append(&bar);
    gtk::ListBoxRow::builder()
        .child(&b)
        .activatable(false)
        .build()
}
