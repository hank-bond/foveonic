//! Lists the Merrill stages that can be inspected and what each is compared against.

use crate::{nodes::finish::reference_saturation, render::RenderRequest};

/// The camera stages these settings run, in pipeline order.
pub(super) fn outputs(settings: &RenderRequest) -> Vec<&'static str> {
    let mut names = vec!["final", "sensor.layers", "black.levels", "black.histogram"];
    if settings.multiscale_noise_selected() || settings.directional_banding_selected() {
        names.push("shield-noise.layers");
        if settings.directional_banding_selected() {
            names.push("row-guard.layers");
        }
        if settings.multiscale_noise_selected() {
            names.push("multiscale.layers");
        }
    }
    names.push("calibration.layers");
    if settings.parameters.processing_sections.corrections {
        names.push("repair.layers");
    }
    if settings.recipe.highlight_restoration {
        names.extend(["highlight.layers", "highlight.density"]);
    }
    if settings.recipe.noise.speckles.enabled {
        names.push("despeckle.layers");
    }
    if settings.reference_rows_selected() {
        names.extend(["banding.layers", "banding.rows"]);
    }
    if settings.recipe.is_monochrome() {
        if settings.directional_banding_selected() {
            names.push("column.layers");
        }
        names.extend(["mono.mix", "mono.directional"]);
        if settings.reference_banding_selected() {
            names.push("mono.column");
        }
        if settings.noise_enabled() && settings.recipe.noise.monochrome_luminance > 0 {
            names.push("mono.filtered");
        }
        if settings.recipe.noise.speckles.enabled {
            names.push("mono.despeckle");
        }
        if settings.recipe.monochrome_controls().has_texture_output() {
            names.push("mono.texture");
        }
        names.extend(["detail.signal", "monochrome.rgb"]);
        if settings.recipe.sharpen_selected() {
            names.push("sharpen.rgb");
        }
        names.push("tone.rgb");
        return names;
    }
    if settings.recipe.merrill_reconstruction().is_some() {
        names.extend([
            "noise.layers",
            "noise.edges",
            "column.layers",
            "detail.raw-ratio",
            "pattern.mask",
            "detail.ratio",
        ]);
        names.push("texture.change");
    }
    names.push("color.rgb");
    if settings.recipe.color_dq_selected() {
        names.push("color-dq.rgb");
    }
    if settings.recipe.merrill_reconstruction().is_some() {
        names.extend(["reconstruction.rgb", "detail.signal"]);
    }
    if !settings.recipe.noise.neutralize_shadows.is_neutral() {
        names.extend(["shadow-neutralize.input", "shadow-neutralize.rgb"]);
    }
    names.push("tone.rgb");
    if !reference_saturation::is_identity(settings.recipe.reference_saturation()) {
        names.push("saturation.rgb");
    }
    if settings.recipe.sharpen_selected() {
        if settings.recipe.merrill_reconstruction().is_none() {
            names.push("detail.signal");
        }
        names.push("sharpen.rgb");
    }
    names
}

/// The stage a camera output is compared against: the operation's actual input.
pub(super) fn comparison(settings: &RenderRequest, output: &str) -> Option<&'static str> {
    if output == "shadow-neutralize.rgb" {
        return Some("shadow-neutralize.input");
    }
    let mut input = "sensor.layers";
    for (name, enabled) in [
        (
            "shield-noise.layers",
            settings.multiscale_noise_selected() || settings.directional_banding_selected(),
        ),
        ("row-guard.layers", settings.directional_banding_selected()),
        ("multiscale.layers", settings.multiscale_noise_selected()),
        ("calibration.layers", true),
        (
            "repair.layers",
            settings.parameters.processing_sections.corrections,
        ),
        ("highlight.layers", settings.recipe.highlight_restoration),
        ("despeckle.layers", settings.recipe.noise.speckles.enabled),
        ("banding.layers", settings.reference_rows_selected()),
    ] {
        if enabled {
            if output == name {
                return Some(input);
            }
            input = name;
        }
    }
    if settings.recipe.is_monochrome() {
        let column = if settings.reference_banding_selected() {
            "mono.column"
        } else {
            "mono.mix"
        };
        let filtered = settings.noise_enabled() && settings.recipe.noise.monochrome_luminance > 0;
        let clean = if filtered { "mono.filtered" } else { column };
        return match output {
            "column.layers" if settings.directional_banding_selected() => Some(input),
            "mono.texture" => Some(if settings.recipe.noise.speckles.enabled {
                "mono.despeckle"
            } else {
                clean
            }),
            "mono.directional" => Some("mono.mix"),
            "mono.column" if settings.reference_banding_selected() => Some("mono.mix"),
            "mono.filtered" if filtered => Some(column),
            "mono.despeckle" if settings.recipe.noise.speckles.enabled => Some(clean),
            "sharpen.rgb" if settings.recipe.sharpen_selected() => Some("monochrome.rgb"),
            _ => None,
        };
    }
    if settings.recipe.merrill_reconstruction().is_some()
        && matches!(output, "noise.layers" | "column.layers")
    {
        return Some(input);
    }
    let base = if settings.recipe.color_dq_selected() {
        "color-dq.rgb"
    } else {
        "color.rgb"
    };
    match output {
        "color-dq.rgb" if settings.recipe.color_dq_selected() => Some("color.rgb"),
        // It names the last color stage's image, so it has no stage of its own
        // to compare against.
        "reconstruction.rgb" => None,
        "sharpen.rgb" if settings.recipe.sharpen_selected() => {
            Some(if !settings.recipe.noise.neutralize_shadows.is_neutral() {
                "shadow-neutralize.rgb"
            } else if settings.recipe.merrill_reconstruction().is_some() {
                "reconstruction.rgb"
            } else {
                base
            })
        }
        "saturation.rgb"
            if !reference_saturation::is_identity(settings.recipe.reference_saturation()) =>
        {
            Some("tone.rgb")
        }
        _ => None,
    }
}
