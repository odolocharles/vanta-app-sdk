pub mod layout;
pub mod theme;
pub mod typography;
pub mod widgets;

use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, Label, Orientation};

use vanta_app_core::AppMetadata;

pub struct AppShell {
    pub window: ApplicationWindow,
    pub header: GtkBox,
    pub toolbar: GtkBox,
    pub content: GtkBox,
}

impl AppShell {
    pub fn new(application: &Application, metadata: &AppMetadata) -> Self {
        let window = ApplicationWindow::builder()
            .application(application)
            .title(&metadata.name)
            .default_width(960)
            .default_height(640)
            .build();

        window.add_css_class("vanta-app");

        let root = GtkBox::new(Orientation::Vertical, 0);
        root.add_css_class("vanta-app-root");

        let header = GtkBox::new(Orientation::Horizontal, 12);
        header.set_margin_top(12);
        header.set_margin_bottom(12);
        header.set_margin_start(20);
        header.set_margin_end(20);
        header.add_css_class("vanta-header");

        let app_title = Label::new(Some(&metadata.name));
        app_title.set_xalign(0.0);
        app_title.add_css_class("vanta-app-title");

        header.append(&app_title);

        let toolbar = GtkBox::new(Orientation::Horizontal, 8);
        toolbar.set_margin_start(20);
        toolbar.set_margin_end(20);
        toolbar.add_css_class("vanta-toolbar");

        let content = GtkBox::new(Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(20);
        content.set_margin_start(20);
        content.set_margin_end(20);
        content.set_vexpand(true);
        content.add_css_class("vanta-content");

        root.append(&header);
        root.append(&toolbar);
        root.append(&content);

        window.set_child(Some(&root));

        Self {
            window,
            header,
            toolbar,
            content,
        }
    }

    pub fn install_theme(&self) {
        let display = gtk4::prelude::WidgetExt::display(&self.window);
        theme::install(&display);
    }

    pub fn set_content_spacing(&self, spacing: i32) {
        self.content.set_spacing(spacing);
    }

    pub fn present(&self) {
        self.window.present();
    }
}
