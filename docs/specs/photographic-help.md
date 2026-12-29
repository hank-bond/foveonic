---
summary: "Control help explains photographic effects in plain English, with reviewed A/B crops where they teach the adjustment clearly."
kind: reference
status: accepted
implementation: conforming
---

# Photographic control help

## Requirements

- Editing controls, advanced controls and their link buttons, inspection choices, and scope choices **must** have explanations written for people familiar with photo editing, without assuming programming or Foveon sensor knowledge.
- Missing inspection help **must not** prevent opening the menu or selecting a supported processing output. Coverage checks **must** include the Quattro DP and SD stage catalogues as well as Classic and Merrill.
- Noise preset and Detail zero/default explanations **must** live in hover popovers, not as a persistent note below the controls. Use simple photographic language; professional photography knowledge **may** be assumed, but Merrill architecture expertise **must not** be assumed.
- Help **should** explain what changes, when it is useful, and the important tradeoff. It **must** describe the implemented behavior, including neutral/off settings and relevant dependencies. Technical names alone are not explanations.
- Highlight recovery **must** have help explaining Auto, the shared 0 to 1 Threshold, its neutralization/color tradeoff, and how manual 0 differs from switching recovery off where available. It **must** remain distinct from tone Highlights and avoid promising recovery of lost capture detail.
- Help for [automatic rows](./editor-workflow.md#automatic-rows) **must** include a separate Auto section under its own heading, following the control's description. It **must** combine one shared description of how to turn Auto on and off, using ⌘ on macOS and Ctrl elsewhere, with one plain line saying what Auto does for that control. The control's main help **must not** repeat those mechanics.
- Advanced help **must** explain the visible effect and how to switch between following a basic control and a separate manual setting. Camera-dependent noise presets **must not** be presented as uniformly increasing strength or as off at zero.
- Example comparisons **should** use obvious, intuitive crops from real photographs. Each pair **must** show the same crop at the same scale, name the settings, and hold unrelated settings fixed. Companion settings needed for the effect **must** be stated.
- Minimum/maximum comparisons **should** be used when informative; representative values or off/on comparisons **may** replace uninformative extremes.
- Example crops **must** be reviewed before becoming application help assets. If existing sources do not demonstrate an effect clearly, request a suitable photograph from the owner rather than exaggerating or claiming a subtle difference is obvious.

## Structure and authorship (owner, 2026-12-06)

- Each help popover **must** open with one plain sentence saying what the control changes in the photograph. That sentence is all a hover shows.
- The rest of a control's help **must** stay folded until the person asks for it with a **More** control inside the popover: when to use it, the tradeoff, values that are not obvious, the Auto section, the DNG note and any example comparison. Example images **must not** appear before More is opened.
- A **Learn more** link **must** open the control's section of the website guide for the installed version.
- Help text **must** come from one source per control that both the app and the website read. The folded detail is the same text as the guide's reference section for that control.
- Short text (the sentence and the folded detail) is drafted simply and in a friendly voice from each control's facts and reviewed by the owner. The owner chooses example images and writes longer guide material, including tips on using a control well.
- The DNG explanation lives once in the guide. Each control's DNG note says only whether its edit is applied to the pixels or stored in the color profile and tone curve.

## When help appears

- An application setting **must** choose when help popovers appear: **On hover**, the default, or **While holding ⌘** (**Ctrl** outside macOS). It **must** persist with the other [application settings](./gui-workspace.md#implementation-direction) and sit in the Settings window with a one-line description.
- While holding the modifier, help **must** appear only while the modifier is held and the pointer is over the control. Pressing the modifier over a control **must** show its help without moving the pointer. Releasing it **must** hide the help.
- The setting **must** cover every help popover: editing controls and their Auto sections, example comparisons, inspection choices and comparison controls, scope choices, and navigator and viewport gestures, including help on disabled controls. One shared gate **must** decide this, not each control.
- Tooltips that name an icon button or tool, show a status, or show file and capture details are not help. They **must** keep appearing on hover.

## Standalone comparisons

The explicit comparison creator must also accept a source X3F and a JSON list of labelled rendering arguments for release illustrations. Shared arguments apply to every variant. Reuse the existing renderer, colour-profile conversion and common framing, without reading GUI edits. Freeze one renderer executable for each run. A grid may use ordinary row order or a clockwise progression across two complete rows. Save a labelled sRGB PNG outside application help assets. Generating a standalone comparison must not change checked-in help images.

## Popover presentation

- Popover body text, notes, and captions **must** use the app's normal 13 pt body style. They **must not** use tiny footnote text.
- Titles **must** use the app's normal heading style. The example photograph's name **must** appear to the right of the title in the same header row, using the normal 13 pt body size in italics. The viewport information bar remains the smallest text tier.
- The example name **must** come from the manifest's source filename with its extension removed, without a separate author-maintained display field.
- Popovers **must** inherit the app's shared button, spacing, background, and border styling. The image and caption **must** form one card with a small offset border. The caption **must** touch the image's bottom edge and use a slightly lighter gray background. Switching examples **must not** shift the card or image.

## Highlights example

Use `sunlit-red-flower.x3f` at Exposure −0.5 EV, with the same oriented crop `(1150,2094)–(2292,3123)` inclusive (1143×1030 pixels) in all three views:

- **Off:** flower color remains, but bright leaves show harsh yellow clipping.
- **Auto:** yellow leaf patches are removed, but leaves become too pale and petals show posterized, flat patches.
- **0.7** on Merrill corresponds to the earlier +0.8 EV setting. Flower color is largely retained and leaf color looks more natural in this photograph.

This example teaches the correction/color tradeoff, not a universal recommended value. Keep other edits fixed and review the rendered crops before embedding them.

## Bad pixels and Speckles examples

These examples **must** distinguish automatic camera repair from editable Speckles. The original comparisons used Off/On variants with the companion correction enabled, Exposure 0 EV, Sunlight white balance, Standard color mode, Noise and Detail off, and sharpening off. Only Speckles has an editor switch and a current comparison. The earlier Bad pixels example documents why repair is automatic. Enlarge each 64×64-pixel crop to 400×400 and identify the enlargement in the note.

- **Historical Bad pixels example.** The source was `glossy-leaves-and-buds.x3f`, centered on the 2×2 magenta defect at `(1582,2737)`, with inclusive crop `(1550,2705)–(1613,2768)`. Speckles alone leaves this patch; Bad pixels repairs it.
- **Speckles:** use `turquoise-still-life.x3f`, centered on the isolated magenta dot at `(1278,1993)`, with inclusive crop `(1246,1961)–(1309,2024)`. Bad pixels alone leaves this dot; Speckles repairs it.

These magnified examples explain defect correction, not general grain reduction. Do not imply that either correction replaces the other.

## Row banding example

Use `paper-and-recycling-can.x3f` at Exposure +3 EV, with the inclusive oriented crop `(1940,3672)–(2339,4071)` at native 400×400 pixels. The original comparison showed Row banding Off/On with Noise, Detail and sharpening off and Bad pixels, Speckles and highlight correction enabled. Review the example against the new Noise controls before regenerating it.

The note **must** identify the brightened shadow and explain that the stripes appear vertical because this photograph is rotated. Both views **must** use the same exposure without artificially amplifying the removed pattern. This is the Row banding correction, separate from the Banding noise slider.

## Comparison management

- Official source X3Fs **must** be hosted without editing sidecars in one long-lived supplemental [Example photographs release](https://github.com/hank-bond/foveonic/releases/tag/example-photographs). New files **may** be appended; published filenames and contents **must** remain stable. Source provenance **may** identify photographs by official filename.
- Downloads **must** use an ignored local directory and skip existing files. Importing **must not** overwrite local originals or modify local editing sidecars.
- Each comparison **must** have a stable ID and a manifest recording its copy, source filename, oriented crop, common rendering recipe, and at least two labeled variants with their setting differences and captions.
- Image generation **must** be a separate explicit step. Manifests and generated sRGB PNGs **must** be checked into the repository together after review. Changing rendering settings **must** be followed by explicit image regeneration; copy-only changes **must not** require rerendering.
- Normal application builds **must** check that every referenced PNG exists at its declared dimensions and embed the existing assets. Builds **must not** download sources, render photographs, or require Python, the original X3Fs, or GPU execution.
- One shared popover template **must** switch a fixed-size image and caption with labeled variant buttons. Hover help **must** remain accessible on disabled controls. Example selection **must not** change photographic settings, request image processing, or alter export.

## Implementation direction

Text-only controls keep their existing hover popovers. Reviewed comparisons use the shared manifest-driven template. Follow the [maintenance workflow](../help-examples.md) when adding examples. The [text/example review plan](../../plans/archived/photographic-help.md) records source-image findings, and the [comparison plan](../../plans/archived/help-comparisons.md) records tooling, integration checks, and owner acceptance of the implemented examples and interface. Unembedded review candidates remain optional future examples. Processing behavior remains unchanged.
