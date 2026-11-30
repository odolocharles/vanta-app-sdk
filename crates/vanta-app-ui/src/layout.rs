use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Orientation, ScrolledWindow};

pub fn horizontal(spacing: i32) -> GtkBox {
    GtkBox::new(Orientation::Horizontal, spacing)
}

pub fn vertical(spacing: i32) -> GtkBox {
    GtkBox::new(Orientation::Vertical, spacing)
}

pub fn padded(container: &GtkBox, padding: i32) {
    container.set_margin_top(padding);
    container.set_margin_bottom(padding);
    container.set_margin_start(padding);
    container.set_margin_end(padding);
}

pub fn scrollable(child: &impl IsA<gtk4::Widget>) -> ScrolledWindow {
    let scroll = ScrolledWindow::new();
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(child));
    scroll
}
