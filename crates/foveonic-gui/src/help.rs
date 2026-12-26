//! Explains editing controls, inspection stages, scopes, and navigator gestures in photographic language, and gates when that help appears.

use crate::preferences::Scope;
use eframe::egui::{self, os::OperatingSystem};

/// Application setting for when help popovers appear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Popovers {
    #[default]
    OnHover,
    /// Only while ⌘ (Ctrl elsewhere) is held, for people who find hover help distracting.
    WhileHoldingCommand,
}
impl Popovers {
    pub const ALL: [Self; 2] = [Self::OnHover, Self::WhileHoldingCommand];
    pub fn label(self, os: OperatingSystem) -> String {
        match self {
            Self::OnHover => "On hover".into(),
            Self::WhileHoldingCommand => format!("While holding {}", click_modifier(os)),
        }
    }
}

fn popovers_id() -> egui::Id {
    egui::Id::unique("help popovers")
}

/// Give help the application setting. Help reads it from the context
/// because it is attached deep inside panels that do not see preferences.
pub fn configure(ctx: &egui::Context, popovers: Popovers) {
    ctx.data_mut(|data| data.insert_temp(popovers_id(), popovers));
}

/// The one gate every help popover passes.
fn allowed(ctx: &egui::Context) -> bool {
    match ctx.data(|data| data.get_temp(popovers_id()).unwrap_or_default()) {
        Popovers::OnHover => true,
        Popovers::WhileHoldingCommand => ctx.input(|input| input.modifiers.command),
    }
}

/// Attach the same explanation to editable and read-only controls.
pub fn attach(response: egui::Response, text: &str) -> egui::Response {
    if !allowed(&response.ctx) {
        return response;
    }
    response.on_hover_text(text).on_disabled_hover_text(text)
}

pub fn control(response: egui::Response, label: &str) -> egui::Response {
    let example = match label {
        "Highlight correction" => Some("highlight-correction"),
        "Bad pixels" => Some("bad-pixels"),
        "Speckles" => Some("speckles"),
        "Correct row offsets" => Some("row-banding"),
        _ => None,
    };
    let text = editing(label);
    if !allowed(&response.ctx) || (example.is_none() && text.is_none()) {
        return response;
    }
    let automatic = automatic(label);
    let show = move |ui: &mut egui::Ui| {
        let section = |ui: &mut egui::Ui| {
            if let Some(line) = automatic {
                automatic_section(ui, line);
            }
        };
        match example {
            Some(id) => crate::help_examples::show(ui, id, section),
            None => {
                ui.label(text.unwrap_or_default());
                section(ui);
            }
        }
    };
    response.on_hover_ui(show).on_disabled_hover_ui(show)
}

/// Rows with Auto end their help with one section: how Auto works on every
/// such row, then what it does for this one.
fn automatic_section(ui: &mut egui::Ui, line: &str) {
    ui.separator();
    ui.label(egui::RichText::new("Auto").strong());
    ui.label(automatic_mechanics(ui.ctx().os()));
    ui.label(line);
}

/// The Auto interaction every automatic row shares.
fn automatic_mechanics(os: OperatingSystem) -> String {
    let modifier = click_modifier(os);
    format!(
        "Auto follows this photo's automatic value, shown as the blue mark on the slider. {modifier}-click the slider or value, or type \"auto\" in the value, to turn it on. Drag or type a number to set your own. {modifier}-click again in Auto to keep the automatic value as your own."
    )
}

/// What Auto does for each automatic row, in photographic rather than pipeline terms.
pub(crate) fn automatic(label: &str) -> Option<&'static str> {
    Some(match label {
        "Exposure" => {
            "Auto cancels the exposure compensation you dialed in on the camera, so each photo starts as metered. Choose what it cancels (Bracket, Dial or Both) under Auto exposure source in Tone’s menu. Auto is unavailable when the photo does not record that compensation."
        }
        "Highlight correction" => {
            "Auto uses the camera’s own starting point, which is 0 on the slider. Use the checkbox to turn correction off without losing your setting."
        }
        "Sharpen" => {
            "Auto uses the camera’s default sharpening for this photo."
        }
        "ColorDQ gain" => "Auto picks the amount from camera data while Noise is on.",
        _ => return None,
    })
}

pub fn editing(label: &str) -> Option<&'static str> {
    Some(match label {
        "Color Range" => {
            "The checkbox bypasses this editor while retaining its values. Select a color swatch, then adjust Hue, Saturation or Lightness. The rainbow swatch adjusts all colors. Lightness also works in Monochrome without replacing the sensor mixture. These edits are baked into DNG and TIFF. Double-click a slider to reset it."
        }
        "Color Range Hue" => {
            "Rotates the selected colors by up to 30 degrees in perceptual hue. Zero leaves hue unchanged. Inactive in Monochrome."
        }
        "Color Range Saturation" | "Advanced Saturation" => {
            "Uses the same saturation shoulder as Universal in the selected original subject-color range. Positive amounts favor muted colors. The range is -1 to +1, with zero unchanged. Prevent saturation clipping in the Editing menu governs all saturation controls. Inactive in Monochrome."
        }
        "Saturation method" => {
            "Camera uses the camera family's own saturation response. Universal adjusts perceptual colorfulness with gamut protection, saturation contrast and overlapping tonal amounts. This choice is independent of Tone. Inactive values are retained. Universal adjustments bake into DNG pixels."
        }
        "Dehaze" => {
            "Positive removes haze and its color cast. Negative adds haze. Zero leaves the photograph unchanged. Auto estimates the shadow tone across the photo and shows it in the swatch. Turn Auto off to adjust that detected color manually. Resetting Corrections restores its configured default. Use the eyedropper on a dark, hazy area or set a manual color. Quality analyzes the complete working image. Speed uses a smaller whole-photo estimate. Dehaze also bakes into TIFF and DNG."
        }
        "Haze shadow tone" => {
            "Pick a dark area affected by haze. The surrounding patch supplies a stable haze color. The picker exits after one click. Auto returns to whole-photo estimation. Escape cancels and Space pans."
        }
        "Brightness" => {
            "Shifts midtone brightness while holding black and nominal white in place. Uses an anchored curve after spatial HDR and before the camera response. Preserves RGB ratios. Zero is neutral. This is tonal shaping, not exposure in stops. Baked into DNG when active."
        }
        "Adaptive" => {
            "Adaptive offers Disabled, Natural and Strong in Universal tone. The Camera method leaves Adaptive disabled and retains your Universal choice for switching back. Natural fits a regional HDR starting response after recovery and Color mode. Strong uses more demanding visibility targets while protecting Natural’s sampled shadows. Each profile has shared caps in Tone’s menu → Adaptive limits. Quality estimates from every working-image sample. Speed uses reduced whole-photo guidance. Both adapt preview resolution to the displayed image size. Exposure refits the baseline using the retained guide. Artistic HDR remains an additional edit. Blacks gently reveals structured near-black detail that remains after the broader correction. DNG bakes the spatial gain."
        }
        "Perceptual saturation" => {
            "Adjusts colorfulness at constant perceptual lightness and hue. Positive favors muted colors. The range is -1 to +1. Negative tames vivid colors preferentially. Zero is neutral and -1 removes chroma when tonal saturation controls are zero. Global and tonal amounts add together. Inactive in Monochrome."
        }
        "Prevent color clipping" => {
            "Shared by Camera, Universal and Basic/Advanced Color Range saturation. On, each saturation operation shoulders its additions toward its native color boundary while preserving existing signed values and headroom. Off, Camera saturation keeps its unguarded response and perceptual saturation can exceed the boundary. Later rendering may still clip or change hue."
        }
        "Reference saturation" => {
            "Controls camera saturation. One is unchanged, zero is grayscale. The Camera method is independent of the Tone method. Prevent saturation clipping in the Editing menu shoulders positive additions; disable it for the original unguarded response."
        }
        "Saturation contrast" => {
            "Positive separates colorfulness: muted colors become quieter and vivid colors stronger. Negative compresses the difference: muted colors rise and vivid colors soften. Preserves perceptual lightness and hue, with working-gamut protection. Zero is unchanged. Inactive in Monochrome."
        }
        "Perceptual ranges" => {
            "Saturation by tone: Shadows, Midtones and Highlights have overlapping crossovers and weights that sum to one. They follow Exposure and the camera curve's middle-gray pivot. Bands do not reselect pixels as you adjust them. These masks are pointwise, unlike the spatial HDR filter."
        }
        "Color Range Lightness" => {
            "Brightens or darkens the selected original subject colors using the same stabilized gain in Color and Monochrome. Zero leaves brightness unchanged."
        }
        "Tone method" => {
            "Camera uses the camera family's own tonal response and Shadows/Highlights. Universal adds shared dynamic-range controls, anchored Brightness and Clarity while retaining the base camera appearance. Saturation has its own independent section and method. Inactive values remain saved."
        }
        "Local contrast" => {
            "Adjusts texture contrast independently of Noise, Fine/Coarse Detail and sharpening. Negative smooths tonal texture. Positive adds definition. Zero is unchanged and skips filtering. Runs before the camera tone response and bakes into DNG. Keep the X3F and sidecar to change the adjustment."
        }
        "Sharpening method" => {
            "Camera retains the camera family's own sharpening response. Universal replaces its creative sharpening with shared Amount, Radius, Threshold and Halo suppression controls, while sensor reconstruction remains active. The two methods keep independent amounts. Universal runs before the camera tone response and is baked into DNG."
        }
        "Universal amount" => {
            "Strengthens edges in the finished color or monochrome image. Zero turns it off. Universal replaces Camera sharpening instead of adding another sharpening pass. Applies to preview, TIFF and DNG samples."
        }
        "Universal radius" => {
            "Controls the spatial size of sharpened edges in native-image pixels. Small values emphasize fine edges. Larger values create broader definition and can make outlines visible."
        }
        "Sharpen threshold" => {
            "Excludes weak brightness differences from sharpening. Increase it to leave smooth skin and noise alone. Zero sharpens all differences."
        }
        "Halo suppression" => {
            "Restrains bright and dark outlines introduced near strong edges. Higher values limit overshoot more strongly and can soften the sharpening effect."
        }
        "Red" | "Yellow" | "Green" | "Cyan" | "Blue" | "Magenta" => {
            "Changes brightness according to the subject's original white-balanced color. Positive brightens and negative darkens. The color selection stays independent of the layer mixture. Nearly gray subjects are protected. Color and Monochrome use the same response, baked into DNG samples. Keep the X3F to change a baked adjustment."
        }

        "White balance" => {
            "Corrects the color cast of the light so whites and grays look neutral. Choose a preset close to the lighting, then judge skin tones and neutral objects. It also affects how color noise is treated."
        }
        "Warmth" => {
            "Biases the selected white balance toward warm or cool light. Zero retains Custom, As Shot or the chosen camera preset. This is a relative adjustment, not a recorded Kelvin temperature. DNG retains an editable neutral and profile interpretation."
        }
        "Tint" => {
            "Biases the selected white balance toward magenta or green. Zero preserves the selected or sampled Custom balance. It shares the same linear adjustment in display, TIFF and DNG."
        }
        "Rendering" => {
            "Color reconstructs a color photograph. Monochrome uses the camera family’s dedicated mixing, filtering and detail processing. Merrill captures recorded as Monochrome open here automatically. Switching to Color keeps a normal color look and retains your saved saturation and color choices. Switching does not discard source color."
        }
        "RGB Mix" => {
            "Mixes reconstructed red, green and blue channels before monochrome contrast and detail. Drag inside the dashed triangle or select a channel corner. The fixed CIE xy illustration is a guide to channel proportions. Reset restores the file's initial proportions."
        }
        "Neutralize shadows" => {
            "Reduces green and magenta contamination in dark, nearly gray regions. Brightness texture is retained. This is an appearance adjustment, not an estimate of the original scene color. 0 bypasses it."
        }
        "Shadow limit" => {
            "Upper brightness boundary in stops below nominal linear white, before display exposure. More negative values restrict correction to deeper shadows."
        }
        "Color tolerance" => {
            "Maximum relative regional colorfulness. Lower values protect more genuine colors. Higher values can neutralize stronger casts, but can also weaken real muted shadow colors."
        }
        "Hue width" => {
            "Angular tolerance around the observed green/magenta direction. Wider settings affect more neighboring hues."
        }
        "Speckle method" => {
            "Camera repairs isolated bright or dark extrema. Compact targets bright points and small clusters using unchanged ring neighborhoods. Real tiny highlights can also be affected. Both operate before color conversion."
        }
        "Speckle threshold" => {
            "Multiplies the camera-derived detection threshold. Lower values remove more points and can remove fine scene detail. 1 keeps it unchanged."
        }
        "Speckle size" => {
            "Maximum neighborhood diameter in native sensor pixels. 3 checks isolated points. 5 and 7 also check wider rings for compact clusters. Wider settings can affect tiny real features."
        }
        "Color Mix" => {
            "Mixes overlapping color-sensitive sensor layers before monochrome reconstruction. Drag within the dashed triangle or select a pure R, G, or B corner. The fixed anchors on the CIE xy illustration represent layer proportions, not measured sensor primaries. Display gamut settings do not affect this control. Blue-only can give cleaner high-ISO monochrome. Reset restores equal proportions. DNG bakes this selection. Retain the X3F and sidecar to change it."
        }
        "Mono noise" => {
            "Reduces monochrome grain. Choose 0 for the least smoothing and 4 for the strongest. Strong smoothing can soften fine texture."
        }
        "Mono banding" => {
            "Sets Column strength for sensor-column stripes in the mixed signal. Correct row offsets controls the other sensor axis separately. Camera rotation can change how these directions appear. Choose 0 to 4. 0 still applies correction. It also influences Speckles independently of the color noise controls."
        }
        "Color mode" => {
            "Chooses the camera's color and contrast look, such as a more natural or vivid rendering. This is a starting look, not just a saturation adjustment. It can also change the tone curve."
        }
        "Exposure" => {
            "Makes the photo brighter or darker, measured in stops: +1 doubles brightness and −1 halves it. This acts after noise reduction and detail processing. Start here for overall brightness. Brightening can reveal noise or turn bright areas white. Darkening cannot recover detail lost when the photo was taken."
        }
        "Saturation" => {
            "Bypasses saturation while retaining its amounts and method. Tone and Color Range stay independent. Universal offers perceptual Amount, Contrast and overlapping Shadows/Midtones/Highlights. Chromatic adjustments are inactive in Monochrome."
        }
        "Contrast" => {
            "Changes the separation between dark and light tones. Higher values give a punchier look. Lower values give a softer look. Strong contrast can hide detail in shadows and highlights. 0 keeps the starting contrast for the selected rendering mode."
        }
        "Tonal ranges" => {
            "HDR adjustments for Blacks, Shadows, Highlights and Whites. Positive values brighten and negative values darken. Zero preserves the camera look. Surrounding brightness across several scales preserves texture. Values range from -1 to +1. The range pivot follows the camera curve and Exposure. DNG bakes active HDR using the same spatial response as the preview. The camera look stays in metadata."
        }
        "Shadows" => {
            "Shapes the darker part of the tone curve. Use it to change how much detail you see in dark areas without relying only on Exposure. Opening shadows can reveal grain and color noise. This is a tone adjustment, not local shadow recovery. 0 leaves it unchanged."
        }
        "Highlights" => {
            "Shapes the brighter part of the tone curve. Use it to adjust the appearance of bright surfaces and their tonal separation. It is not highlight recovery: detail lost at capture cannot be brought back by this slider. 0 leaves it unchanged."
        }
        "Tone" => {
            "Temporarily bypasses exposure and tonal edits while preserving their values. Saturation and Color Range remain independent. The selected camera color mode and its base tone curve remain active."
        }
        "Sharpening" => {
            "Temporarily bypasses final sharpening while preserving its amount and Auto selection. Zero sharpening is already neutral."
        }
        "Noise" => {
            "Enables chromatic, luminance and column noise cleanup. Switching it off preserves your settings and leaves Detail independent. Automatic ColorDQ follows Noise. A manual ColorDQ override remains independent."
        }
        "Detail" => {
            "Enables Fine and Coarse brightness texture adjustments independently of Noise. Switching it off uses neutral detail while preserving your amounts and sizes. At 1 both amounts already recombine neutrally and the spatial detail filters are skipped."
        }
        "Noise and Detail" => {
            "Enables the camera's noise reduction and detail restoration. Too much smoothing can look waxy. Too much restored detail can bring noise back. Shared sensor corrections remain independently selectable."
        }
        "Chroma noise" => {
            "Reduces colored speckles and blotches, especially in shadows. For Merrill, higher positions remove more colored grain independently of texture contrast. Start at 2. The five settings run from 0 to 4. At 0 the added chromatic cleanup is off, while shared sensor corrections remain active. Quattro retains its camera presets. Compare smooth areas and fine color texture: cleanup can also remove real color detail."
        }
        "Merrill noise method" => {
            "Camera uses the camera family's own noise cleanup. Multiscale filters the three sensor layers together at several sizes to reduce colored blotches. Rows uses shield measurements for row correction. Rows + Columns includes broader row correction and column correction, which can change shadow tint. Compare shadow color, fine detail, and remaining grain. Both color and monochrome can use either method. Switching Noise off preserves the selected method."
        }
        "Luma noise" => {
            "Reduces grain rather than colored blotches. For Merrill, higher positions use more cleaned brightness evidence without adding contrast gain. Fine and Coarse detail set texture restoration separately. Start at 2. At 0 the added brightness cleanup is off, while shared sensor corrections remain active. Quattro retains its camera presets. Compare smooth areas with hair, leaves, or fabric: smoother results can lose fine texture."
        }
        "Banding noise" => {
            "Sets Camera banding's Column strength. Correct row offsets enables a separate automatic correction along the other sensor axis. Snaps to five presets: 2 is the starting point, and 0 still applies correction. Higher positions use a wider, stronger estimate, which can affect fine texture. A rotated photograph can show these stripes horizontally."
        }
        "Banding enabled" => {
            "Turns the selected banding cleanup on or off independently of the general noise method. Keep Noise enabled to apply it. Switching banding off preserves its method, sizes, strengths, and Camera row choice."
        }
        "Banding method" => {
            "Camera offers Column strength and a separate Correct row offsets switch. Directional offers horizontal and vertical cleanup at Fine and Coarse widths. Both choices reduce aligned stripe patterns. Switching methods preserves both sets of controls."
        }
        "Band strength" => {
            "Scales the estimated brightness and color stripes in this width range. It targets aligned bands without increasing general Luma cleanup. Zero turns off this range's added correction. Start gently and compare real edges, colored detail, and remaining bands."
        }
        "Band size" => {
            "Sets this range's neighborhood width in native sensor pixels. Larger values reach wider stripes. Zoom and export size do not change these units. Fine and Coarse sizes stay ordered."
        }
        "Smooth / Crisp" => {
            "Balances smoother rendering against crisper texture. It selects the camera's linked detail-restoration, local-contrast and sharpening settings. The middle position is the normal starting point. Color and luminance noise remain separate controls."
        }
        "Align layers" => {
            "The lens places each color at a slightly different size, so the lower sensor layers do not sit exactly on the top layer. This option measures the difference from the center to the corners in each photo and moves the middle and bottom layers back by a fraction of a pixel. Compare high-contrast edges and fine branches halfway to the corners at 200% zoom for thin color fringes. The effect is small in distant scenes and larger at close focus. The first use on a photo takes longer because the photo is measured. Photos with too little shared detail and LOW or MED files stay unchanged. Off by default."
        }
        "Defringe" => {
            "Reduces the thin green, purple and orange fringes that Align layers leaves around branches and other edges. The lens does not focus every color equally sharply, and small displacements remain that change from place to place. This option measures both across the photo, moves the middle and bottom layers by the rest, and gives a softer layer back the fine detail that a sharper layer shows. It checks around every pixel that the detail is really missing, so subjects at another distance are left alone. Compare high-contrast edges at 200% zoom. Fine detail can also look crisper. Needs Align layers. Off by default."
        }
        "Fine detail" => {
            "Restores the smallest brightness textures after noise cleanup, including hair edges and pores. 0 suppresses this texture, 1 restores it at unit strength, and higher values enhance it. Coarse detail controls broader texture separately. Noise and real texture can occupy the same scale."
        }
        "Fine size" => {
            "Size of the Fine/Coarse boundary. 1 keeps the tuned default. Higher values include broader structures in Fine detail. The two bands share this boundary. Set a detail amount away from 1, then inspect texture.change in Color or mono.texture in Monochrome to see its effect. Double-click to reset."
        }
        "Coarse size" => {
            "Width of the additional blur separating Coarse detail from broad shading. 1 keeps the tuned default. Higher values include broader structures in Coarse detail. Set a detail amount away from 1 and inspect texture.change in Color or mono.texture in Monochrome to see its effect. Both amounts at 1 recombine neutrally regardless of size. Double-click to reset."
        }
        "Coarse detail" => {
            "Restores medium-scale brightness texture and local contrast, including skin relief and fabric. Lower values give a gentler appearance while retaining broad shading. 1 restores unit strength. Higher values emphasize relief. Fine detail controls smaller structures separately."
        }
        "ColorDQ gain" => {
            "Tames fine color speckles using camera information. Too much can also weaken real color detail. 0 turns it off. This is different from Saturation. Compare a shadow crop before increasing it."
        }
        "Highlight recovery" => {
            "Controls the camera's transition toward neutral color in very bright areas. This is separate from the Highlights brightness adjustment. It cannot recover information that all sensor layers lost."
        }
        "Sharpness" => {
            "Adds edge definition to Quattro reconstruction. 0 keeps the camera's baseline detail processing. Higher values strengthen proportional detail and add sharpening to each color channel."
        }
        "Sharpen" => {
            "Emphasizes edges to make the finished photo look crisper. 0 turns it off. Higher amounts can exaggerate grain and create light or dark outlines around edges. It cannot restore detail that was never recorded."
        }
        "TIFF space" => {
            "Chooses the color space written into TIFF pixels and its matching embedded profile. Camera preserves the stored sRGB or Adobe RGB space. sRGB is convenient for sharing. Adobe RGB and ProPhoto RGB retain wider color ranges for color-managed editing. This does not change the preview or DNG."
        }
        "Bad pixels" => crate::help_examples::text("bad-pixels"),
        "Correct row offsets" => crate::help_examples::text("row-banding"),
        "Highlight correction" => crate::help_examples::text("highlight-correction"),
        "Highlight method" => {
            "Classic uses the existing highlight correction and its camera-relative threshold. Color Field: Local uses 64 local brightness sweeps. Color Field: Global solves the full brightness system for smoother gradients at higher cost. Both share the same color reconstruction and tuning. Both use full-sensor recovery and the supported 8px color grid. Your Classic threshold and shared color-field selectivity strength are retained. The Highlights row below edits the selected method's parameter."
        }
        "Color-field highlights" => {
            "Controls which mixed color evidence can steer highlight reconstruction. The default, 0, keeps the original behavior. Increase the strength toward 1 to reject more inconsistent evidence and reduce color bleeding. Strong settings can also discard real color variation in flowers, fabric or skin. This does not add a neutral tint or change brightness reconstruction. Local and Global share the strength. Double-click resets to 0."
        }
        "Advanced corrections" => {
            "Bad pixels uses camera-recorded defects and defaults on. Merrill Speckles is in Noise. Other camera families retain their Speckles toggle here. Collapsing preserves your settings."
        }
        "Speckles" => crate::help_examples::text("speckles"),
        _ => return None,
    })
}

/// The modifier key for Command-clicks, named as each system shows it.
fn click_modifier(os: OperatingSystem) -> &'static str {
    if matches!(os, OperatingSystem::Mac | OperatingSystem::IOS) {
        "⌘"
    } else {
        "Ctrl"
    }
}

pub fn navigator(os: OperatingSystem) -> String {
    let modifier = click_modifier(os);
    format!(
        "With Pointer (V), click a photograph to select it or drag to pan without changing the editing selection. Space temporarily pans while another photograph tool is selected. Drag the navigator's outlined region to pan. Double-click the main image or navigator to switch between Fit and your snap zoom (200% by default). Main-image zoom keeps the clicked point under the cursor. Navigator zoom centres the clicked image location. Click 100%, 200%, or 400% to zoom immediately. {modifier}-click a button to select the snap zoom without changing the current view. The colored underline marks the snap target, not the current zoom. Your choice is remembered across restarts. Percentages use display pixels per image pixel, including on Retina displays."
    )
}

pub fn scope(mode: Scope) -> &'static str {
    match mode {
        Scope::Histogram => {
            "Shows how much of the image falls at each brightness level: dark on the left, bright on the right. Colored curves show the separate colors. Use it to judge tonal balance. It measures the selected inspection stage, not always the finished photo. Reaching an edge does not by itself prove detail was lost at capture."
        }
        Scope::Parade => {
            "Shows red, green, and blue side by side, with dark values at the bottom and bright values at the top. Each panel follows the image from left to right. Use it to compare color balance and spot an uneven color cast. In sensor views, the panels are sensor layers, not finished red, green, and blue colors."
        }
        Scope::Waveform => {
            "Shows where dark and bright areas fall across the image: left to right matches the photo, and higher means brighter. Colors overlap. The white trace shows overall brightness for color images. Useful for finding bright or dark regions. All scopes measure the selected inspection stage, independently of any single-color display view."
        }
    }
}

pub fn inspection(name: &str) -> Option<&'static str> {
    Some(match name {
        "sensor.rgb" => {
            "Original low-resolution red and green sensor layers with blue averaged over each four-phase cell. These are uncalibrated camera codes."
        }
        "phase-gain.blue" => {
            "Blue after the supplied camera gain maps, resized and applied to each sensor phase. This is a calibration inspection output, before reconstruction."
        }
        "sensor.blue" => {
            "Original blue sensor readings at full sensor resolution, before calibration. This plane has twice the width and height of sensor.rgb."
        }
        "extraction.rgb" => {
            "Low-resolution sensor layers after offset and channel-gain extraction. These remain camera codes before later calibration and reconstruction."
        }
        "extraction.blue" => {
            "Full-resolution blue after offset and channel-gain extraction, before later calibration and reconstruction."
        }
        "blue-refresh.rgb" => {
            "Low-resolution sensor layers with their blue component refreshed from the full-resolution blue readings. This is preparation for calibration, not finished RGB."
        }
        "hlp.rgb" => {
            "Sensor layers after sparse blue calibration and camera shading gains. Compare with blue-refresh.rgb to inspect those calibration changes."
        }
        "hlp.blue" => {
            "Full-resolution blue after sparse-pixel calibration and camera shading gains, before sparse-pixel repair."
        }
        "hlp.scratch" => {
            "Intermediate sensor samples retained before color-dependent calibration gains. This small diagnostic buffer supports sparse-pixel calibration and is not a complete photograph."
        }
        "hlp-repair.rgb" => {
            "Calibrated sensor layers after repairing sparse blue sample locations. Compare with hlp.rgb to see that repair."
        }
        "hlp-repair.blue" => {
            "The full-resolution blue plane after repairing sparse sample locations. Compare with hlp.blue before general defect correction."
        }
        "phase-detection.rgb" => {
            "Sensor layers after camera-recorded phase-detection pixel correction. These grayscale layer views remain unprocessed camera readings."
        }
        "phase-detection.blue" => {
            "Full-resolution blue after camera-recorded phase-detection pixel correction, before further blue-plane cleanup."
        }
        "blue-pattern.blue" => {
            "The blue plane after correcting the camera's aperture-dependent sensor pattern. Compare with phase-detection.blue to inspect the change."
        }
        "chroma-repair.single" => {
            "Sensor layers after the first camera-recorded color-defect repair pass, before the combined repair pass."
        }
        "chroma-repair.rgb" => {
            "Sensor layers after the combined camera-recorded color-defect repair. Compare with chroma-repair.single before speckle and cluster correction."
        }
        "chroma-despeckle.rgb" => {
            "Sensor layers after isolated color-speckle correction. This targets individual outliers before clustered defects are repaired."
        }
        "chroma-clusters.rgb" => {
            "Sensor layers after camera-recorded groups of color defects have been repaired. These are grayscale sensor layers, not finished color channels."
        }
        "purple-fringe.rgb" => {
            "Sensor layers after the supported camera's optical purple-fringe correction, before highlight restoration."
        }
        "luma-repair.directional" => {
            "Directional estimates used to repair defects in the full-resolution blue plane. This is an intermediate guide, not a finished brightness image."
        }
        "luma-repair.dark-offsets" => {
            "Estimated dark-reference offsets used by blue-plane defect correction. Values describe correction offsets rather than scene brightness."
        }
        "luma-despeckle.dark-pairs" => {
            "Dark-reference estimates after paired speckle correction, before those estimates are used to repair the blue plane."
        }
        "luma-repair.blue" => {
            "Full-resolution blue after camera-recorded brightness-defect repair, before isolated speckle correction."
        }
        "luma-despeckle.blue" => {
            "Full-resolution blue after isolated brightness-speckle correction, before clustered defects are repaired."
        }
        "luma-clusters.blue" => {
            "Full-resolution blue after camera-recorded brightness-defect clusters have been repaired."
        }
        "blue-mismatch.blue" => {
            "Full-resolution blue after correcting differences between sensor sample phases. Compare with luma-clusters.blue to inspect the change before reconstruction."
        }
        "highlight-restoration.recovery-mask" => {
            "White marks pixels with a channel reconstructed near saturation using color relationships elsewhere in the photograph. This is separate from the tone Highlights adjustment."
        }
        "highlight-restoration.rgb" => {
            "Sensor layers after reconstructing bright clipped areas from the remaining layer information. This is separate from the Highlights tone adjustment and cannot recreate all lost detail."
        }
        "noise.rgb" => {
            "Noise-filtered low-resolution sensor layers used as the base for Quattro reconstruction. The full-resolution blue detail is combined later."
        }
        "noise.source-after" => {
            "The companion sensor-layer history retained after noise processing. Reconstruction compares this source information with the filtered base."
        }
        "shading.rgb" => {
            "The filtered sensor-layer base after spatial color-shading compensation for the selected white balance."
        }
        "shading.source-after" => {
            "The retained sensor-layer source history after the same spatial color-shading compensation as the filtered base."
        }
        "shading.blue" => {
            "Full-resolution blue after spatial color-shading compensation for the selected white balance, before reconstruction."
        }
        "raw-color.rgb" => {
            "Low-resolution sensor-derived color after camera color-response processing. These components are still reconstruction guidance rather than the finished displayed RGB."
        }
        "sector-color.rgb" => {
            "Color-response guidance after the selected color mode's hue and saturation corrections, before full-resolution reconstruction."
        }
        "reconstruction.residual" => {
            "Brightness-detail guidance extracted while combining the color base with blue sensor detail. It is a reconstruction diagnostic, not a finished photograph."
        }
        "residual.rgb" => {
            "Reconstructed RGB after residual-detail filtering and highlight-guided finishing, before local contrast and sharpening."
        }
        "reconstruction.detail" => {
            "The brightness-detail signal retained for final adaptive sharpening. It can include both real texture and sensor noise."
        }
        "local-contrast.rgb" => {
            "Reconstructed RGB after local contrast processing, before adaptive sharpening and the final photographic tone response."
        }
        "crop.rgb" => {
            "The finished photo after its active image crop and orientation have been applied. The surrounding sensor margins are excluded."
        }
        "red-detail.layers" => {
            "Sensor layers after red-channel detail recovery, before highlight restoration. Only the red sensor layer changes."
        }
        "chroma.small-layers" => {
            "Sensor layers after narrow chroma smoothing. Components remain sensor readings rather than finished RGB."
        }
        "chroma.layers" => {
            "Sensor layers after broader chroma smoothing, before camera color conversion."
        }
        "color.corrected-layers" => {
            "Sensor layers after the nonlinear color-noise correction, retained as reconstruction guidance."
        }
        "color.codes" => {
            "Linear working RGB in camera processing code units, before reconstruction and photographic tone."
        }
        "reconstruction.codes" => {
            "Linear working RGB after detail and noise reconstruction. The camera's ISO selects the reconstruction method."
        }
        "chroma.rgb-codes" => {
            "Linear working RGB after broad recursive chroma smoothing, following detail reconstruction."
        }
        "root.rgb" => {
            "Nonlinear working RGB used for detail and tone processing. Its code values are not linear brightness."
        }
        "mono.mix" => {
            "WB-normalized sensor-layer mixing before monochrome filtering or any color matrix. Single linear brightness component."
        }
        "mono.directional" => {
            "Horizontal range-weighted monochrome means for column correction and zero-noise neighborhood processing."
        }
        "mono.column" => {
            "Mixed monochrome after gated column-offset correction in fixed row blocks."
        }
        "mono.filtered" => {
            "Dedicated 19-square histogram-weighted monochrome noise filtering. No color denoising is applied."
        }
        "color-editor.guide" => {
            "Clean white-balanced color used to classify color ranges and stabilize their adjustments, independently of the rendering mode or sensor mixture."
        }
        "dehaze.rgb" => {
            "Linear RGB after haze correction. Compare Input to see the color and contrast change before the camera tone response."
        }
        "dehaze.input" => {
            "Uncorrected linear RGB used for automatic haze estimation and shadow-tone picking."
        }
        "color-editor.rgb" => {
            "Linear RGB after color-range Hue, Saturation and Lightness. Monochrome applies the same Lightness response to its sensor mixture. Compare with Input to see the combined color and brightness change."
        }
        "mono.texture" => {
            "Fine and coarse texture adjustments on the cleaned monochrome image. Compare with Input to see the combined detail change."
        }
        "mono.despeckle" => "Monochrome speckle correction using its dedicated neighborhood plane.",
        "monochrome.rgb" => {
            "Linear monochrome after processing gain, replicated into equal neutral channels. No color matrix or residual color reconstruction is applied."
        }
        "final" => {
            "The finished photo with all enabled edits. This is the result used for export. Choose RGB to see the normal color image."
        }
        "sensor.layers" => {
            "The original recorded sensor readings, before white balance or corrections. This camera records three overlapping color-sensitive layers at each pixel. These grayscale views are not the finished red, green, and blue channels, so a dark or unusual-looking layer is not necessarily a problem."
        }
        "calibration.layers" => {
            "Sensor readings after the camera's black-level corrections and your white balance choice, before defect repairs. Each layer is shown in gray, not as a finished color channel."
        }
        "repair.layers" => {
            "Sensor readings after camera-based repairs of faulty pixels and patches. Compare with the earlier stage to inspect a known defect. General grain is not removed here."
        }
        "highlight.layers" => {
            "Sensor readings after an attempt to restore natural-looking color in very bright areas. Compare with repair.layers to inspect highlight color changes. This is separate from the Highlights tone slider and cannot recreate all detail lost at capture."
        }
        "highlight.density" => {
            "A diagnostic map from the camera's original saturation flags. It guides Classic correction, but is not Color field's continuous reliability or donation strength. This is not a brightness image or a measure of recovered detail."
        }
        "shadow-neutralize.input" => {
            "Reconstructed linear RGB before selective shadow neutralization."
        }
        "shadow-neutralize.rgb" => {
            "Linear RGB after green/magenta reduction in dark, nearly neutral regions. Compare Input to inspect color changes and retained brightness texture."
        }
        "despeckle.layers" => {
            "Sensor readings after the extra search for isolated bright, dark, or colored dots. Use this to check remaining speckles before general noise reduction."
        }
        "aligned.layers" => {
            "Sensor layers after the middle and bottom layers were moved onto the top layer by the offsets measured in this photo."
        }
        "defringe.layers" => {
            "Sensor layers after small local displacements and differences in sharpness were matched. Compare with aligned.layers at high-contrast edges."
        }
        "banding.layers" => {
            "Sensor readings after small per-row bias correction. Compare with despeckle to inspect horizontal banding changes before general noise reduction. The three gray layers are not finished color channels."
        }
        "noise.layers" => {
            "The smoothed sensor readings used as the base for detail restoration. Fine texture may look soft here. Some is restored later. The three gray layers are not finished color channels."
        }
        "column.layers" => {
            "Raw sensor layers after column-stripe correction, projected from the processing tiles. This is the input used to estimate brightness/detail texture. The already-filtered base is separate. Useful for checking narrow vertical noise, not final color or tone."
        }
        "detail.raw-ratio" => {
            "Brightness/detail ratio before deterministic pattern suppression. Neutral is 1. Compare with Detail ratio to see the conditioning rather than a final color image."
        }
        "pattern.mask" => {
            "Projected pattern-selection mask: white selects near-neutral ratio texture for deterministic conditioning. Black excludes it. Overlap ramps can appear gray. This does not identify camera defects."
        }
        "noise.edges" => {
            "A diagnostic view of how strongly smoothing can pass through different areas. Brighter values allow more smoothing across an area. Darker values restrict it near detected edges. This is a guide for noise reduction, not a photograph."
        }
        "detail.ratio" => {
            "A diagnostic view of the brightness detail to be restored. Middle gray means no brightness change, lighter means a boost, and darker means a reduction. It is not the finished photo."
        }
        "texture.change" => {
            "The brightness gain from the Fine and Coarse adjustments relative to neutral detail. Middle gray means unchanged, lighter means increased, and darker means decreased. Both detail amounts at 1 produce flat gray. This excludes denoising, broad shading, color conversion, and final sharpening. These are multiplicative gains before color conversion, not final RGB differences."
        }
        "color.rgb" => {
            "The sensor readings converted into red, green, and blue. With Merrill noise reduction enabled, texture has already been restored in the sensor layers before this conversion. The final contrast and brightness look has not yet been applied, so it can look dark or flat."
        }
        "color-dq.rgb" => {
            "The color image after the extra ColorDQ color cleanup, before final tone adjustments. Merrill texture restoration is already included. Compare fine color texture with color.rgb."
        }
        "reconstruction.rgb" => {
            "The reconstructed color image, after the selected Noise and Detail adjustments, color conversion, and any ColorDQ cleanup. Exposure, the final tone curve, saturation, and sharpening have not yet been applied."
        }
        "detail.signal" => {
            "A diagnostic view of fine brightness variation used by the detail processing. Middle gray means no variation. Lighter and darker marks show bright and dark detail. It can contain grain as well as real texture, and is not the finished photo or an exact preview of the Detail slider."
        }
        "finish.base" => {
            "The camera's base photographic image before shared finishing edits. Camera sharpening is included only when that method is selected."
        }
        "linear.sharpen" => {
            "Linear RGB after Universal sharpening and before the camera tone response. Compare with Input to see the sharpening change. This adjustment is baked into DNG samples."
        }
        "linear.local-contrast" => {
            "Linear RGB after pre-curve Local Contrast. Compare with Input to see texture changes before the camera tone curve. This adjustment is baked into DNG samples."
        }
        "finish.tone" => {
            "Photographic RGB after universal contrast and saturation. The base camera look remains present."
        }
        "linear.brightness" => {
            "Linear RGB after anchored midtone shaping, following spatial HDR. Input/Output and Difference compare against its unchanged input. RGB ratios are preserved and the adjustment is baked into DNG."
        }
        "perceptual.input" => "Linear working RGB before Universal saturation and Color Range.",
        "perceptual.rgb" => {
            "Linear working RGB after shared Oklab saturation, before Color Range and the camera curve. Input/Output and Difference use its actual input."
        }
        "perceptual.shadows" => {
            "Shadows weight for saturation by tone. White is fully affected. The three band weights sum to one."
        }
        "perceptual.midtones" => {
            "Midtones weight for saturation by tone. White is fully affected. The three band weights sum to one."
        }
        "perceptual.highlights" => {
            "Highlights weight for saturation by tone. White is fully affected. The three band weights sum to one."
        }
        "tonal-ranges.mask" => {
            "Brightness used to select the tonal ranges. Black represents -8 stops below nominal white and white represents nominal white. A multiscale spatial base smooths small details while respecting strong edges."
        }
        "tonal-ranges.rgb" => {
            "Linear working RGB after the tonal exposure gains, before the camera tone curve. Input/Output and Difference compare it with the actual linear input. Zero adjustments are unchanged."
        }
        "tone.rgb" => {
            "The photo after Exposure and the selected rendering mode's tone curve, including Contrast, Shadows, and Highlights. Classic also includes its saturation adjustment here. Merrill exposes saturation as a later stage. Sharpening is already included."
        }
        "saturation.rgb" => {
            "The photo after the Saturation adjustment. Compare it with tone.rgb to judge the change in color intensity."
        }
        "sharpen.rgb" => {
            "Linear RGB after native brightness-proportional high-pass sharpening, before Exposure and tone. Check high-contrast edges for halos and smooth areas for exaggerated grain."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    /// Hover a button carrying `help` and report, frame by frame, whether
    /// `marker` is drawn. Each step sets whether ⌘ (Ctrl) is held. The pointer
    /// moves only before the first step.
    fn popover_visibility(
        popovers: Popovers,
        help: fn(egui::Response) -> egui::Response,
        marker: &str,
        command_held: &[bool],
    ) -> Vec<bool> {
        popover_visibility_on(true, popovers, help, marker, command_held)
    }

    fn popover_visibility_on(
        enabled: bool,
        popovers: Popovers,
        help: fn(egui::Response) -> egui::Response,
        marker: &str,
        command_held: &[bool],
    ) -> Vec<bool> {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        configure(&ctx, popovers);
        let button = egui::Rect::from_min_size(egui::pos2(20., 700.), egui::vec2(80., 24.));
        // Each frame is a second apart, past egui's tooltip delay, so only
        // the gate decides whether help shows.
        let mut time = 0.;
        let mut frame = |events: Vec<egui::Event>| {
            time += 1.;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800., 1000.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            help(
                                ui.add_enabled_ui(enabled, |ui| {
                                    ui.put(button, egui::Button::new("Control"))
                                })
                                .inner,
                            );
                        });
                    },
                )
                .discard_textures();
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains(marker))
            })
        };
        frame(vec![egui::Event::PointerMoved(button.center())]);
        // A newly shown popover is measured, unseen, for one frame.
        command_held
            .iter()
            .map(|&command| {
                let modifiers = if command {
                    egui::Modifiers::COMMAND
                } else {
                    egui::Modifiers::NONE
                };
                frame(vec![egui::Event::ModifiersChanged(modifiers)]);
                frame(vec![])
            })
            .collect()
    }

    const PLAIN: &str = "Plain help text.";

    fn plain(response: egui::Response) -> egui::Response {
        attach(response, PLAIN)
    }

    #[test]
    fn help_shows_on_hover_by_default() {
        assert_eq!(Popovers::default(), Popovers::OnHover);
        assert_eq!(
            popover_visibility(Popovers::OnHover, plain, PLAIN, &[false]),
            [true]
        );
    }

    #[test]
    fn holding_the_modifier_shows_help_over_the_hovered_control() {
        // Pressing the modifier while already hovering shows help without
        // moving the pointer, and releasing it hides help again.
        assert_eq!(
            popover_visibility(
                Popovers::WhileHoldingCommand,
                plain,
                PLAIN,
                &[false, true, false, true],
            ),
            [false, true, false, true]
        );
    }

    #[test]
    fn help_on_disabled_controls_follows_the_setting() {
        assert_eq!(
            popover_visibility_on(false, Popovers::OnHover, plain, PLAIN, &[false]),
            [true]
        );
        assert_eq!(
            popover_visibility_on(
                false,
                Popovers::WhileHoldingCommand,
                plain,
                PLAIN,
                &[false, true]
            ),
            [false, true]
        );
    }

    #[test]
    fn example_and_auto_popovers_follow_the_setting() {
        let comparison: fn(egui::Response) -> egui::Response =
            |response| control(response, "Highlight correction");
        let auto_row: fn(egui::Response) -> egui::Response =
            |response| control(response, "Exposure");
        for (help, marker) in [
            (
                comparison,
                crate::help_examples::text("highlight-correction"),
            ),
            (auto_row, automatic("Exposure").unwrap()),
        ] {
            assert_eq!(
                popover_visibility(Popovers::OnHover, help, marker, &[false]),
                [true],
                "{marker}"
            );
            assert_eq!(
                popover_visibility(Popovers::WhileHoldingCommand, help, marker, &[false, true]),
                [false, true],
                "{marker}"
            );
        }
    }

    #[test]
    fn popover_choice_names_the_platform_modifier() {
        assert_eq!(
            Popovers::WhileHoldingCommand.label(OperatingSystem::Mac),
            "While holding ⌘"
        );
        assert_eq!(
            Popovers::WhileHoldingCommand.label(OperatingSystem::Windows),
            "While holding Ctrl"
        );
    }
    #[test]
    fn quattro_inspection_catalogues_have_help_before_and_after_metadata_loads() {
        use foveonic::source::{Matrix, MatrixEncoding, Metadata, ProcessingFamily};
        let settings = foveonic::render::Settings::default();
        for output in
            foveonic::inspection::image_outputs(&settings, ProcessingFamily::Quattro, None)
        {
            assert!(inspection(output.name).is_some(), "{}", output.name);
        }
        let mut seen = std::collections::HashSet::new();
        for camera in [80., 81., 82., 83., 40., 41.] {
            let metadata = Metadata::synthetic(
                foveonic::source::ProcessingFamily::Quattro,
                [
                    if camera == 41. { 6656 } else { 5888 },
                    if camera == 41. {
                        4480
                    } else if camera == 40. {
                        3776
                    } else {
                        3672
                    },
                ],
                [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
            )
            .calibrated(foveonic::source::Calibration {
                processing_version: Some(if camera == 41. {
                    [4, 0, 1, 0]
                } else {
                    [3, 1, 2, 0]
                }),
                matrices: [
                    ("CAMERAID", vec![camera]),
                    ("CamsysVersion", vec![0., 3., 2.]),
                    ("CaptureISO", vec![100.]),
                    ("CaptureAperture", vec![4.]),
                ]
                .into_iter()
                .map(|(name, values)| {
                    (
                        name.into(),
                        Matrix {
                            encoding: MatrixEncoding::Float32,
                            representation: "native",
                            dimensions: vec![values.len()],
                            values,
                        },
                    )
                })
                .collect(),
                lists: [("ColorShadingGainRatio".into(), Default::default())].into(),
            });
            for output in foveonic::inspection::image_outputs(
                &settings,
                metadata.record.family,
                Some(&metadata),
            ) {
                assert!(
                    inspection(output.name).is_some(),
                    "camera {camera}: {}",
                    output.name
                );
                seen.insert(output.name);
            }
        }
        for stage in [
            "hlp.scratch",
            "luma-repair.dark-offsets",
            "shading.source-after",
            "sector-color.rgb",
            "purple-fringe.rgb",
            "blue-pattern.blue",
            "final",
        ] {
            assert!(seen.contains(stage), "coverage omitted {stage}");
        }
    }

    #[test]
    fn navigator_help_explains_snap_selection_and_platform_modifier() {
        for (os, modifier) in [
            (OperatingSystem::Mac, "⌘-click"),
            (OperatingSystem::Windows, "Ctrl-click"),
            (OperatingSystem::Nix, "Ctrl-click"),
        ] {
            let text = navigator(os);
            for required in [
                modifier,
                "200% by default",
                "without changing the current view",
                "underline",
                "remembered across restarts",
                "under the cursor",
            ] {
                assert!(text.contains(required), "{required}");
            }
        }
    }

    #[test]
    fn automatic_help_shares_one_description_of_the_interaction() {
        for (os, modifier) in [
            (OperatingSystem::Mac, "⌘-click"),
            (OperatingSystem::Windows, "Ctrl-click"),
            (OperatingSystem::Nix, "Ctrl-click"),
        ] {
            let text = automatic_mechanics(os);
            for required in [modifier, "\"auto\""] {
                assert!(text.contains(required), "{required}");
            }
        }
        for label in [
            "Exposure",
            "Highlight correction",
            "Sharpen",
            "ColorDQ gain",
        ] {
            let line = automatic(label).unwrap();
            assert!(line.starts_with("Auto "), "{label}");
            for repeated in ["A ", "click", "slider and value box"] {
                assert!(!line.contains(repeated), "{label} repeats {repeated:?}");
            }
            assert!(!editing(label).unwrap().contains("A chooses"), "{label}");
        }
    }

    #[test]
    fn every_available_inspection_stage_has_help() {
        let mut settings = foveonic::render::Settings::new("Sunlight", "Standard");
        settings.highlight_restoration = true;
        settings.color_dq_gain = Some(1.);
        settings.saturation = 1.2;
        settings.sharpen_amount = Some(1.);
        settings.reconstruction = Some(Default::default());
        for output in foveonic::inspection::image_outputs(
            &settings,
            foveonic::source::ProcessingFamily::Merrill,
            None,
        ) {
            assert!(inspection(output.name).is_some(), "{}", output.name);
        }
    }

    #[test]
    fn scopes_and_editing_help_explain_important_dependencies() {
        assert!(editing("Exposure")
            .unwrap()
            .contains("after noise reduction"));
        assert!(editing("Sharpen").unwrap().contains("0 turns it off"));
        assert!(editing("Chroma noise").unwrap().contains("cleanup is off"));
        assert!(editing("Luma noise").unwrap().contains("cleanup is off"));
        let repair = editing("Bad pixels").unwrap();
        assert!(repair.contains("information recorded by the camera"));
        assert!(repair.contains("small patches"));
        assert!(repair.contains("Speckles"));
        assert!(editing("Camera-record repair").is_none());
        assert!(editing("Min. badness").is_none());
        assert!(automatic("Min. badness").is_none());
        let recovery = editing("Highlight correction").unwrap();
        assert!(editing("Highlights").unwrap().contains("tone curve"));
        assert_ne!(editing("Highlights"), editing("Highlight correction"));
        assert!(recovery.contains("+1 starts correction one stop later"));
        assert!(recovery.contains("Move it right to only correct brighter"));
        assert!(recovery.contains("flat patches"));
        assert!(recovery.contains("0 matches Auto, not Off"));
        assert!(recovery.contains("Highlights tone slider"));
        assert!(automatic("Highlight correction")
            .unwrap()
            .contains("checkbox"));
        for mode in [Scope::Histogram, Scope::Parade, Scope::Waveform] {
            assert!(!scope(mode).is_empty());
        }
    }
}

#[test]
fn classic_inspection_stages_have_help_and_layer_components() {
    use foveonic::source::{Matrix, MatrixEncoding, Metadata};
    let mut metadata = Metadata::synthetic(
        foveonic::source::ProcessingFamily::Classic,
        [2304, 1531],
        [
            ("CAMMODEL".into(), "SIGMA SD10".into()),
            ("ISO".into(), "100".into()),
        ]
        .into(),
    )
    .calibrated(foveonic::source::Calibration {
        matrices: [(
            "ChromaBlur".into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "native",
                dimensions: vec![1],
                values: vec![128.],
            },
        )]
        .into(),
        ..Default::default()
    });
    let mut settings = foveonic::render::Settings::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    for iso in ["100", "400"] {
        metadata.record.properties.insert("ISO".into(), iso.into());
        for output in
            foveonic::inspection::image_outputs(&settings, metadata.record.family, Some(&metadata))
        {
            assert!(inspection(output.name).is_some(), "{}", output.name);
            if output.name.ends_with("layers") {
                assert_eq!(output.channels, foveonic::inspection::Channels::Layers);
            }
        }
    }
}
