use gtk4::prelude::*;
use gtk4::{Application, Label, Orientation};

use vanta_app_core::{AppContext, AppId, AppMetadata};
use vanta_app_core::permissions::{Capability, CapabilitySet};
use vanta_app_core::runtime::{AppConfig, AppRuntime};
use vanta_app_ui::{widgets, AppShell};

fn main() {
    let application = Application::builder()
        .application_id("org.sorabbyngo.vanta-example")
        .build();

    application.connect_activate(|application| {
        let id = AppId::new("org.sorabbyngo.vanta-example")
            .expect("valid application ID");

        let metadata = AppMetadata::new(
            id,
            "Vanta SDK Showcase",
            "0.1.0",
            "Showcase of shared Vanta application components",
        );
        let declared = CapabilitySet::from_iter([
            Capability::Network,
            Capability::Notifications,
        ]);
        let context = AppContext::with_capabilities(metadata, declared);
        let mut runtime = AppRuntime::new(context, AppConfig::default())
            .expect("valid runtime configuration");

        runtime.initialize().expect("runtime initialization failed");
        runtime.activate().expect("runtime activation failed");
        runtime.logger().info("Application activated");

        let shell = AppShell::new(application, runtime.context().metadata());
        shell.install_theme();

        let intro = Label::new(Some(
            "Shared components for native Vanta applications.",
        ));
        intro.set_xalign(0.0);
        intro.add_css_class("vanta-muted");
        shell.content.append(&intro);

        let search = widgets::search_entry("Search components...");
        shell.content.append(&search);

        let section = widgets::section("Actions", 12);
        let actions = widgets::surface(Orientation::Horizontal, 12);

        let status = Label::new(Some("Ready"));
        status.set_xalign(0.0);

        let primary = widgets::primary_button("Run action");
        let status_for_button = status.clone();

        primary.connect_clicked(move |_| {
            status_for_button.set_text("Action executed.");
        });

        actions.append(&primary);
        actions.append(&widgets::button("Secondary"));
        section.append(&actions);
        section.append(&status);
        shell.content.append(&section);

        let preferences = widgets::section("Preferences", 10);
        let settings = widgets::surface(Orientation::Vertical, 8);

        settings.append(&widgets::settings_row(
            "Appearance",
            Some("Customize the application's visual appearance."),
        ));

        settings.append(&widgets::settings_row(
            "Notifications",
            Some("Manage application notification behavior."),
        ));

        settings.append(&widgets::settings_row(
            "Keyboard shortcuts",
            Some("View and configure keyboard shortcuts."),
        ));

        preferences.append(&settings);
        shell.content.append(&preferences);

        let card_section = widgets::section("Card and Control", 12);
        let card = widgets::card(Orientation::Vertical, 12);

        let card_intro = vanta_app_ui::typography::title("Reusable card");
        card.append(&card_intro);
        card.append(&vanta_app_ui::typography::body(
            "Cards and trailing controls are shared SDK primitives.",
        ));

        let enabled = gtk4::Switch::new();
        enabled.set_active(true);
        card.append(&widgets::settings_row_with_control(
            "Enable feature",
            Some("Example of a settings row with a trailing switch."),
            &enabled,
        ));

        card_section.append(&card);
        shell.content.append(&card_section);

        let information = widgets::section("SDK Components", 8);
        information.append(&widgets::muted_label(
            "Shell, theme, surfaces, sections, buttons, search and settings rows.",
        ));
        information.append(&widgets::muted_label(runtime.context().app_id().as_str()));
        shell.content.append(&information);

        // Capability / permission demonstration.
        let permission_section = widgets::section("Application Permissions", 10);
        let permission_status = Label::new(Some("No permission granted."));
        permission_status.set_xalign(0.0);

        let network_controls = widgets::surface(Orientation::Horizontal, 8);
        let network_grant = widgets::button("Grant Network");
        let network_revoke = widgets::button("Revoke Network");
        let network_action = widgets::primary_button("Run Network Action");

        let permissions = runtime.permissions().clone();
        let status_for_grant = permission_status.clone();
        network_grant.connect_clicked(move |_| {
            match permissions.grant(Capability::Network) {
                Ok(()) => status_for_grant.set_text("Network capability granted."),
                Err(error) => status_for_grant.set_text(&error.to_string()),
            }
        });

        let permissions = runtime.permissions().clone();
        let status_for_revoke = permission_status.clone();
        network_revoke.connect_clicked(move |_| {
            permissions.revoke(Capability::Network);
            status_for_revoke.set_text("Network capability revoked.");
        });

        let permissions = runtime.permissions().clone();
        let status_for_action = permission_status.clone();
        network_action.connect_clicked(move |_| {
            match permissions.check(Capability::Network) {
                Ok(()) => status_for_action.set_text(
                    "Authorized network action executed (demo).",
                ),
                Err(error) => status_for_action.set_text(&error.to_string()),
            }
        });

        network_controls.append(&network_grant);
        network_controls.append(&network_revoke);
        network_controls.append(&network_action);
        permission_section.append(&widgets::muted_label(
            "Network: declared, but requires an explicit grant.",
        ));
        permission_section.append(&network_controls);

        let notification_controls = widgets::surface(Orientation::Horizontal, 8);
        let notification_grant = widgets::button("Grant Notifications");
        let notification_action = widgets::button("Test Notification Permission");

        let permissions = runtime.permissions().clone();
        let status_for_notification_grant = permission_status.clone();
        notification_grant.connect_clicked(move |_| {
            match permissions.grant(Capability::Notifications) {
                Ok(()) => status_for_notification_grant.set_text(
                    "Notifications capability granted.",
                ),
                Err(error) => status_for_notification_grant.set_text(&error.to_string()),
            }
        });

        let permissions = runtime.permissions().clone();
        let status_for_notification_action = permission_status.clone();
        notification_action.connect_clicked(move |_| {
            match permissions.check(Capability::Notifications) {
                Ok(()) => status_for_notification_action.set_text(
                    "Notification permission check passed (demo).",
                ),
                Err(error) => status_for_notification_action.set_text(&error.to_string()),
            }
        });

        notification_controls.append(&notification_grant);
        notification_controls.append(&notification_action);
        permission_section.append(&notification_controls);
        permission_section.append(&permission_status);
        shell.content.append(&permission_section);

        shell.present();
    });

    application.run();
}
