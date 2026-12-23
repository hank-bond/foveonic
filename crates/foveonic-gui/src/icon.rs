//! Loads window and startup artwork while leaving macOS Dock appearances to the app bundle.

/// The window icon on Windows and Linux. macOS takes the Dock icon from the bundle.
#[cfg(any(test, not(any(macos, browser))))]
pub fn window_icon() -> eframe::egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("embedded application icon")
        .into_rgba8();
    eframe::egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    }
}

/// Light and dark artwork for the loading window. The native Dock icon remains system-owned.
pub fn startup_icons(context: &eframe::egui::Context) -> [eframe::egui::TextureHandle; 2] {
    [
        (
            "startup-light",
            include_bytes!("../assets/startup-light.png").as_slice(),
        ),
        (
            "startup-dark",
            include_bytes!("../assets/startup-dark.png").as_slice(),
        ),
    ]
    .map(|(name, bytes)| {
        let image = image::load_from_memory(bytes)
            .expect("embedded startup icon")
            .into_rgba8();
        context.load_texture(
            name,
            eframe::egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            ),
            Default::default(),
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_a_light_background_transparent_exterior_and_preserved_artwork() {
        let icon = super::window_icon();
        assert_eq!([icon.width, icon.height], [1024, 1024]);
        assert_eq!(icon.rgba[3], 0);
        // Match the margins of the compiled macOS tile in the static window icon.
        let alpha = |x: usize, y: usize| icon.rgba[(y * 1024 + x) * 4 + 3];
        assert!(alpha(99, 512) < 128);
        assert!(alpha(100, 512) >= 128);
        assert!(alpha(923, 512) >= 128);
        assert!(alpha(924, 512) < 128);
        let background = &icon.rgba[(150 * 1024 + 512) * 4..(150 * 1024 + 512) * 4 + 4];
        // The shell terrazzo has a warm, off-white base.
        assert!(background[0] > background[1] && background[1] > background[2]);
        assert!(background[2] > 205);
        assert_eq!(background[3], 255);
        let bottom = &icon.rgba[(870 * 1024 + 512) * 4..(870 * 1024 + 512) * 4 + 4];
        assert_eq!(bottom[3], 255);
        assert!(background[0] > bottom[0] + 25);
        assert!(icon
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && p[..3].iter().all(|v| *v < 80)));
        // Icon Composer dithers its sRGB raster export by about one code value.
        for expected in [[35_u8, 122, 255], [115, 226, 40], [255, 55, 35]] {
            assert!(icon.rgba.as_chunks::<4>().0.iter().any(|p| {
                p[3] == 255
                    && p[..3]
                        .iter()
                        .zip(expected)
                        .all(|(&a, b)| a.abs_diff(b) <= 2)
            }));
        }
    }
}
