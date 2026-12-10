//! Shows the interface light where the system reports no light or dark setting, and on Linux reads that setting from the desktop portal.

use eframe::egui::{Context, Theme};

/// Under the System appearance, egui shows the system's theme where the host
/// reports one and this otherwise. Light, because dark is for people who ask
/// for it.
pub const UNREPORTED: Theme = Theme::Light;

pub fn follow_system(ctx: &Context) {
    set_fallback(ctx, UNREPORTED);
    #[cfg(linux)]
    portal::follow(ctx.clone());
}

fn set_fallback(ctx: &Context, theme: Theme) {
    ctx.options_mut(|options| options.fallback_theme = theme);
    ctx.request_repaint();
}

/// winit reports no system theme on Linux, so the desktop's color scheme
/// becomes the fallback. Desktops without the portal keep light.
#[cfg(linux)]
mod portal {
    use ashpd::desktop::settings::{ColorScheme, Settings};
    use eframe::egui::{Context, Theme};
    use futures_util::StreamExt;

    pub fn follow(ctx: Context) {
        let spawned = foveonic::platform::thread::Builder::new()
            .name("desktop-appearance".into())
            .spawn(move || foveonic::platform::block_on(listen(&ctx)));
        if let Err(error) = spawned {
            foveonic::support::report_error("host.appearance", &error, Default::default());
        }
    }

    async fn listen(ctx: &Context) {
        let Ok(settings) = Settings::new().await else {
            return;
        };
        // Subscribed before reading, so a change between the two is not lost.
        let changes = settings.receive_color_scheme_changed().await;
        if let Ok(scheme) = settings.color_scheme().await {
            apply(ctx, scheme);
        }
        let Ok(mut changes) = changes else {
            return;
        };
        while let Some(scheme) = changes.next().await {
            apply(ctx, scheme);
        }
    }

    fn apply(ctx: &Context, scheme: ColorScheme) {
        let theme = match scheme {
            ColorScheme::PreferDark => Theme::Dark,
            ColorScheme::PreferLight | ColorScheme::NoPreference => Theme::Light,
        };
        super::set_fallback(ctx, theme);
    }
}
