//! "Filter column" dialog.

use adw::prelude::*;

use crate::model::query::{ColumnFilter, FilterOp};
use crate::model::types::ColType;

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Between,
    Contains,
    Equals,
    Empty,
    NotEmpty,
}

impl Op {
    fn label(self) -> &'static str {
        match self {
            Op::Between => "is between",
            Op::Contains => "contains",
            Op::Equals => "equals",
            Op::Empty => "is empty",
            Op::NotEmpty => "is not empty",
        }
    }
}

/// Ask the user for a filter on column `col`. `Ok(None)` means cancelled;
/// `Err` carries a message about unparseable input.
pub async fn ask(
    parent: &impl IsA<gtk::Widget>,
    col: usize,
    name: &str,
    ty: ColType,
) -> Result<Option<ColumnFilter>, String> {
    let ops: Vec<Op> = if ty.is_ordinal() {
        vec![
            Op::Between,
            Op::Equals,
            Op::Contains,
            Op::Empty,
            Op::NotEmpty,
        ]
    } else {
        vec![Op::Contains, Op::Equals, Op::Empty, Op::NotEmpty]
    };
    let labels: Vec<&str> = ops.iter().map(|o| o.label()).collect();
    let op_picker = gtk::DropDown::from_strings(&labels);

    let hint = match ty {
        ColType::Date => "e.g. 2024-01-31",
        ColType::DateTime => "e.g. 2024-01-31 13:00",
        _ => "",
    };
    let value = gtk::Entry::builder()
        .placeholder_text("Value")
        .activates_default(true)
        .build();
    let min = gtk::Entry::builder()
        .placeholder_text(if hint.is_empty() { "Minimum" } else { "From" })
        .activates_default(true)
        .hexpand(true)
        .build();
    let max = gtk::Entry::builder()
        .placeholder_text(if hint.is_empty() { "Maximum" } else { "To" })
        .activates_default(true)
        .hexpand(true)
        .build();
    let range = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    range.append(&min);
    range.append(
        &gtk::Label::builder()
            .label("–")
            .css_classes(["dim-label"])
            .build(),
    );
    range.append(&max);

    let inputs = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .vhomogeneous(false)
        .build();
    inputs.add_named(&range, Some("range"));
    inputs.add_named(&value, Some("value"));
    inputs.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("none"));

    let hint_label = gtk::Label::builder()
        .label(hint)
        .visible(!hint.is_empty())
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();

    let sync = {
        let (ops, inputs, hint_label, value, min) = (
            ops.clone(),
            inputs.clone(),
            hint_label.clone(),
            value.clone(),
            min.clone(),
        );
        let has_hint = !hint.is_empty();
        move |picker: &gtk::DropDown| {
            let op = ops[picker.selected() as usize];
            let page = match op {
                Op::Between => "range",
                Op::Contains | Op::Equals => "value",
                Op::Empty | Op::NotEmpty => "none",
            };
            inputs.set_visible_child_name(page);
            hint_label.set_visible(has_hint && op == Op::Between);
            match op {
                Op::Between => min.grab_focus(),
                Op::Contains | Op::Equals => value.grab_focus(),
                _ => false,
            };
        }
    };
    sync(&op_picker);
    op_picker.connect_selected_notify(sync);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&op_picker);
    content.append(&inputs);
    content.append(&hint_label);

    let dialog = adw::AlertDialog::builder()
        .heading(format!("Filter “{name}”"))
        .body("Show only rows where this column…")
        .extra_child(&content)
        .build();
    dialog.add_responses(&[("cancel", "_Cancel"), ("apply", "_Apply")]);
    dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("apply"));
    dialog.set_close_response("cancel");

    // Focus the first input once the dialog is shown.
    let first: gtk::Widget = match ops[op_picker.selected() as usize] {
        Op::Between => min.clone().upcast(),
        _ => value.clone().upcast(),
    };
    dialog.set_focus(Some(&first));

    if dialog.choose_future(Some(parent)).await != "apply" {
        return Ok(None);
    }

    let op = ops[op_picker.selected() as usize];
    let filter = |op, label| Ok(Some(ColumnFilter { col, op, label }));
    match op {
        Op::Between => {
            let parse = |e: &gtk::Entry| -> Result<Option<f64>, String> {
                let t = e.text();
                let t = t.trim();
                if t.is_empty() {
                    return Ok(None);
                }
                ty.key(t)
                    .map(Some)
                    .ok_or_else(|| format!("Couldn't read “{t}” as {}", ty.label().to_lowercase()))
            };
            let (lo, hi) = (parse(&min)?, parse(&max)?);
            let (lt, ht) = (min.text().trim().to_string(), max.text().trim().to_string());
            let label = match (lo, hi) {
                (Some(_), Some(_)) => format!("{name} {lt} – {ht}"),
                (Some(_), None) => format!("{name} ≥ {lt}"),
                (None, Some(_)) => format!("{name} ≤ {ht}"),
                (None, None) => return Ok(None),
            };
            filter(FilterOp::Range { min: lo, max: hi }, label)
        }
        Op::Contains | Op::Equals => {
            let v = value.text().to_string();
            if v.is_empty() {
                return Ok(None);
            }
            if op == Op::Contains {
                filter(
                    FilterOp::Contains(v.clone()),
                    format!("{name} contains “{v}”"),
                )
            } else {
                filter(FilterOp::Equals(v.clone()), format!("{name} = “{v}”"))
            }
        }
        Op::Empty => filter(FilterOp::Empty, format!("{name} is empty")),
        Op::NotEmpty => filter(FilterOp::NotEmpty, format!("{name} is not empty")),
    }
}
