use gtk4::gdk;
use gtk4::CssProvider;

pub const TOKENS: &str = r#"
    @define-color vanta_bg #14171c;
    @define-color vanta_surface #1d2229;
    @define-color vanta_surface_elevated #272e37;
    @define-color vanta_text #edf1f5;
    @define-color vanta_muted #a0aab6;
    @define-color vanta_accent #78a9ff;
    @define-color vanta_border #38414c;

    .vanta-app {
        background-color: @vanta_bg;
        color: @vanta_text;
    }

    .vanta-app-root {
        background-color: @vanta_bg;
        color: @vanta_text;
    }

    .vanta-header {
        background-color: @vanta_surface;
        border-radius: 14px;
        padding: 8px;
    }

    .vanta-toolbar {
        background-color: transparent;
    }

    .vanta-app-title {
        color: @vanta_text;
        font-weight: 700;
        font-size: 16px;
    }

    .vanta-content {
        color: @vanta_text;
    }

    .vanta-surface {
        background-color: @vanta_surface;
        color: @vanta_text;
        border-radius: 14px;
        padding: 16px;
    }

    .vanta-surface-elevated {
        background-color: @vanta_surface_elevated;
        color: @vanta_text;
        border-radius: 12px;
        padding: 12px;
    }

    .vanta-muted {
        color: @vanta_muted;
    }

    .vanta-section {
        background-color: transparent;
    }

    .vanta-section-title {
        color: @vanta_text;
        font-weight: 600;
        font-size: 14px;
    }

    .vanta-settings-row {
        background-color: @vanta_surface;
        border-radius: 10px;
        padding: 12px;
    }

    .vanta-settings-row-title {
        color: @vanta_text;
        font-weight: 500;
    }

    .vanta-sidebar {
        background-color: @vanta_surface;
        border-radius: 14px;
        padding: 12px;
    }

    .vanta-navigation-item {
        text-align: left;
        border-radius: 10px;
        padding: 10px 12px;
    }

    .vanta-navigation-item:hover {
        background-color: @vanta_surface_elevated;
    }

    .vanta-accent {
        color: @vanta_accent;
    }

    .vanta-card {
        background-color: @vanta_surface;
        border: 1px solid @vanta_border;
        border-radius: 14px;
        padding: 16px;
    }

    .vanta-app button {
        border-radius: 10px;
    }

    .vanta-app button.vanta-button {
        padding: 8px 14px;
    }

    .vanta-app button.vanta-button-primary {
        background-color: @vanta_accent;
        color: @vanta_bg;
        font-weight: 600;
    }

    .vanta-app button.vanta-button-primary:hover {
        background-color: lighter(@vanta_accent);
    }

    .vanta-app entry.vanta-search,
    .vanta-app searchentry.vanta-search {
        background-color: @vanta_surface_elevated;
        color: @vanta_text;
        border: 1px solid @vanta_border;
        border-radius: 10px;
        padding: 8px 12px;
    }

    .vanta-app entry.vanta-search:focus,
    .vanta-app searchentry.vanta-search:focus {
        border-color: @vanta_accent;
    }

    .vanta-typography-title {
        font-size: 24px;
        font-weight: 700;
        color: @vanta_text;
    }

    .vanta-typography-subtitle {
        font-size: 16px;
        color: @vanta_muted;
    }

    .vanta-typography-heading {
        font-size: 18px;
        font-weight: 600;
        color: @vanta_text;
    }

    .vanta-typography-body {
        font-size: 14px;
        color: @vanta_text;
    }
"#;

pub fn install(display: &gdk::Display) {
    let provider = CssProvider::new();
    provider.load_from_data(TOKENS);

    gtk4::style_context_add_provider_for_display(
        display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/* Semantic typography */
