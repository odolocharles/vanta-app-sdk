use gtk4::prelude::*;
use gtk4::Label;

fn label(text: &str, class: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class(class);
    label
}

pub fn title(text: &str) -> Label {
    label(text, "vanta-typography-title")
}

pub fn subtitle(text: &str) -> Label {
    label(text, "vanta-typography-subtitle")
}

pub fn heading(text: &str) -> Label {
    label(text, "vanta-typography-heading")
}

pub fn body(text: &str) -> Label {
    label(text, "vanta-typography-body")
}
