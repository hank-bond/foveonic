//! Lists the Merrill stages that can be inspected and what each is compared against.

use crate::{nodes::finish::reference_saturation, render::Settings};

/// The camera stages these settings run, in pipeline order.
pub(super) fn outputs(settings: &Settings) -> Vec<&'static str> {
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
    if settings.repair.is_some() {
        names.push("repair.layers");
    }
    if settings.highlight_restoration {
        names.extend(["highlight.layers", "highlight.density"]);
    }
    if settings.despeckle {
        names.push("despeckle.layers");
    }
    if settings.reference_rows_selected() {
        names.extend(["banding.layers", "banding.rows"]);
    }
    if settings.is_monochrome() && settings.directional_banding_selected() {
        names.push("column.layers");
    }
    if settings.layer_alignment_selected() {
        names.push("aligned.layers");
    }
    if settings.defringe_selected() {
        names.push("defringe.layers");
    }
    if settings.is_monochrome() {
        names.extend(["mono.mix", "mono.directional"]);
        if settings.reference_banding_selected() {
            names.push("mono.column");
        }
        if settings.parameters.processing_sections.noise && settings.monochrome.noise > 0 {
            names.push("mono.filtered");
        }
        if settings.despeckle {
            names.push("mono.despeckle");
        }
        if settings.monochrome.has_texture_output() {
            names.push("mono.texture");
        }
        names.extend(["detail.signal", "monochrome.rgb"]);
        if settings.sharpen_selected() {
            names.push("sharpen.rgb");
        }
        names.push("tone.rgb");
        return names;
    }
    if settings.merrill_reconstruction().is_some() {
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
    if settings.color_dq_selected() {
        names.push("color-dq.rgb");
    }
    if settings.merrill_reconstruction().is_some() {
        names.extend(["reconstruction.rgb", "detail.signal"]);
    }
    if !settings.neutralize_shadows.is_neutral() {
        names.extend(["shadow-neutralize.input", "shadow-neutralize.rgb"]);
    }
    names.push("tone.rgb");
    if !reference_saturation::is_identity(settings.reference_saturation()) {
        names.push("saturation.rgb");
    }
    if settings.sharpen_selected() {
        if settings.merrill_reconstruction().is_none() {
            names.push("detail.signal");
        }
        names.push("sharpen.rgb");
    }
    names
}

/// The stage a camera output is compared against: the operation's actual input.
pub(super) fn comparison(settings: &Settings, output: &str) -> Option<&'static str> {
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
        ("repair.layers", settings.repair.is_some()),
        ("highlight.layers", settings.highlight_restoration),
        ("despeckle.layers", settings.despeckle),
        (
            "column.layers",
            settings.is_monochrome() && settings.directional_banding_selected(),
        ),
        ("banding.layers", settings.reference_rows_selected()),
        ("aligned.layers", settings.layer_alignment_selected()),
        ("defringe.layers", settings.defringe_selected()),
    ] {
        if enabled {
            if output == name {
                return Some(input);
            }
            input = name;
        }
    }
    if settings.is_monochrome() {
        let column = if settings.reference_banding_selected() {
            "mono.column"
        } else {
            "mono.mix"
        };
        let filtered =
            settings.parameters.processing_sections.noise && settings.monochrome.noise > 0;
        let clean = if filtered { "mono.filtered" } else { column };
        return match output {
            "mono.texture" => Some(if settings.despeckle {
                "mono.despeckle"
            } else {
                clean
            }),
            "mono.directional" => Some("mono.mix"),
            "mono.column" if settings.reference_banding_selected() => Some("mono.mix"),
            "mono.filtered" if filtered => Some(column),
            "mono.despeckle" if settings.despeckle => Some(clean),
            "sharpen.rgb" if settings.sharpen_selected() => Some("monochrome.rgb"),
            _ => None,
        };
    }
    if settings.merrill_reconstruction().is_some()
        && matches!(output, "noise.layers" | "column.layers")
    {
        return Some(input);
    }
    let base = if settings.color_dq_selected() {
        "color-dq.rgb"
    } else {
        "color.rgb"
    };
    match output {
        "color-dq.rgb" if settings.color_dq_selected() => Some("color.rgb"),
        // It names the last color stage's image, so it has no stage of its own
        // to compare against.
        "reconstruction.rgb" => None,
        "sharpen.rgb" if settings.sharpen_selected() => {
            Some(if !settings.neutralize_shadows.is_neutral() {
                "shadow-neutralize.rgb"
            } else if settings.merrill_reconstruction().is_some() {
                "reconstruction.rgb"
            } else {
                base
            })
        }
        "saturation.rgb" if !reference_saturation::is_identity(settings.reference_saturation()) => {
            Some("tone.rgb")
        }
        _ => None,
    }
}
