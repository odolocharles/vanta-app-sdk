use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation};

pub fn surface(orientation: Orientation, spacing: i32) -> GtkBox {
    let container = GtkBox::new(orientation, spacing);
    container.add_css_class("vanta-surface");
    container
}

pub fn section(title: &str, spacing: i32) -> GtkBox {
    let container = GtkBox::new(Orientation::Vertical, spacing);
    container.add_css_class("vanta-section");

    let heading = Label::new(Some(title));
    heading.set_xalign(0.0);
    heading.add_css_class("vanta-section-title");

    container.append(&heading);
    container
}

pub fn muted_label(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("vanta-muted");
    label
}

pub fn button(text: &str) -> gtk4::Button {
    let button = gtk4::Button::with_label(text);
    button.add_css_class("vanta-button");
    button
}

pub fn primary_button(text: &str) -> gtk4::Button {
    let button = button(text);
    button.add_css_class("vanta-button-primary");
    button
}

pub fn search_entry(placeholder: &str) -> gtk4::SearchEntry {
    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.add_css_class("vanta-search");
    entry
}

pub fn settings_row(title: &str, description: Option<&str>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.set_hexpand(true);
    row.add_css_class("vanta-settings-row");

    let text_group = GtkBox::new(Orientation::Vertical, 4);
    text_group.set_hexpand(true);

    let title_label = Label::new(Some(title));
    title_label.set_xalign(0.0);
    title_label.add_css_class("vanta-settings-row-title");
    text_group.append(&title_label);

    if let Some(description) = description {
        let description_label = muted_label(description);
        description_label.set_wrap(true);
        text_group.append(&description_label);
    }

    row.append(&text_group);
    row
}

pub fn sidebar() -> GtkBox {
    let sidebar = GtkBox::new(Orientation::Vertical, 8);
    sidebar.set_width_request(220);
    sidebar.add_css_class("vanta-sidebar");
    sidebar
}

pub fn navigation_item(label: &str) -> gtk4::Button {
    let item = gtk4::Button::with_label(label);
    item.set_halign(gtk4::Align::Fill);
    item.add_css_class("vanta-navigation-item");
    item
}

pub fn card(orientation: Orientation, spacing: i32) -> GtkBox {
    let container = GtkBox::new(orientation, spacing);
    container.add_css_class("vanta-card");
    container
}

pub fn settings_row_with_control(
    title: &str,
    description: Option<&str>,
    control: &impl IsA<gtk4::Widget>,
) -> GtkBox {
    let row = settings_row(title, description);
    row.set_valign(gtk4::Align::Center);
    control.set_valign(gtk4::Align::Center);
    row.append(control);
    row
}
