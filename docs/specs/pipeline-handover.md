---
summary: "Each camera family hands its RGB image to one shared function through one handover value, and a render resolves its settings once."
kind: reference
status: accepted
implementation: incomplete
---

# Pipeline handover and resolved settings

Two facts about every camera family's pipeline are kept in several hand-written copies that must agree and are not checked against each other: how a family hands its RGB image to the shared edits, and how a recipe's settings are rewritten before a build. This document gives each one owner. Both copies were found in the code on 2026-11-30, and the probe of a mosaic camera would otherwise add a fourth copy of the first.

Families keep their hand-written sensor-side builds. The declared list of steps, methods and defaults is [plan item 3](../../plans/general-raw-editor.md#work), and the step-organised saved recipe is item 2. Both are outside this document.

## The handover

The shared RGB boundary is where a family's image becomes linear RGB that holds real image only: the photograph and any exposed margin the camera keeps around it, with the photograph's window stated ([decided](./camera-pipelines.md) 2026-11-28). Everything after it is shared, and nothing after it may depend on which family produced the image.

### Today

All three families call the one shared list of edits, `linear_edits::build`. What each one repeats is the code around that call, about 330 lines in all (`merrill/photographic.rs`, the linear route of `classic.rs`, the linear route of `quattro.rs`):

- the alias to `linear.base` and its inspection check;
- the Dehaze basis: monochrome, or the camera matrix with fixed luminance weights;
- the Adaptive Tone response curve, from the camera response at a neutral baseline;
- the `Context` for the shared edits;
- the closure that prepares the response once for the brightness pivot and keeps it for the response node;
- the framing of a reduced grid after the shared edits;
- the response node;
- Reference saturation after the response.

Classic and Merrill use `BuiltRecipe::cut` to frame the photograph. Quattro crops with `CodeCrop` before the boundary. [Region extraction](../../crates/foveonic/src/render/recipes/mod.rs) also serves monochrome and guide inputs independently of framing.

Shared edits also call back into the family. Adaptive Tone builds a whole-photo image at another scale, the Color Editor builds a neutral color guide, and the DNG bake builds a reference of the edits. Each goes through `build_camera`, which looks the family up from X3F metadata. The color guide sets Foveon-only fields itself: reconstruction, ColorDQ, despeckle sharpening and the color mode preset.

### Rule

A family's build ends by returning one handover value. One shared function takes it and runs everything from white balance to Reference saturation. The handover states:

- **Image:** the built recipe at the boundary, its color space, its nominal white, and the photograph's window within it.
- **Guides:** the white that shared guides classify against, and the working scale, which each family computes in its own way.
- **Dehaze basis:** prepared on demand. Classic and Merrill derive the camera matrix lazily, and a malformed matrix must fail only when Dehaze needs it.
- **Response:** the family's camera response. It prepares itself for the recipe and for a neutral baseline, gives the brightness pivot, and adds its node. Merrill takes the pivot from its tone table and the others from the response, so the response supplies the pivot. Classic's baseline also resets saturation, so the baseline is the response's own.
- **Framing:** what a reduced grid does after the shared edits, if anything.
- **Reference saturation:** whether it follows the response.

A family whose response fuses with its last sensor step when no shared edit is active keeps that branch before the handover, as Classic and Quattro do. A new camera needs only the handover.

Re-entry goes through the family, not a metadata lookup. The shared edits ask the family for a whole-photo image at a scale and for a neutral color guide. Each family decides what those mean for its own settings, so the Foveon-only fields leave the shared code. DNG export stays an X3F feature, and its methods (`build_dng`, `dng_appearance`, the white balance bias space) leave `FamilyRecipe` for an X3F-only trait, so a family without DNG export implements nothing for it. Both wait for the capture record and the owner of a supported original (plan items 5 and 6), which give a photograph's family a camera-neutral answer, and are done when the mosaic probe (item 8) needs them (owner, 2026-11-30).

Every family cuts to the photograph's window the same way, through `BuiltRecipe::cut`. This removes Merrill's hand-built cut sites. `calibration::encode` takes the window from the family instead of reading the photograph's area by name.

## Resolved settings

### Today

A recipe's settings are rewritten before and during a build, and the same chain is computed separately at several sites:

- `with_camera_choices` and `resolved_exposure` (`recipes/mod.rs`);
- `dng_settings`, DNG only, which resolves tone before sections where the photographic route resolves after;
- `processing_settings`;
- `active_tone_settings`;
- `finishing::camera_settings`;
- Quattro's section overrides at the start of its build;
- the regional clone for rotated patches.

The chain is recomputed by the photographic build, the DNG appearance, the DNG bake (`linear_edits::bake`), the DNG writer's history and inspection. The DNG saturation fault fixed on 2026-11-30 was two of these copies disagreeing.

### Rule

One function resolves a recipe for a family and an export kind, and every site reads its result. It returns the camera-side and shared-side settings, because a family builds without the shared edits that run after it. The result stays `Settings` until the step-organised recipe (item 2) gives resolved values their own type.

`execution_settings` stays separate. It decides the render request (scale and region), not what the recipe means.

The resolution must keep every side effect exactly:
- a disabled Tone section sets exposure to zero, and Classic's response reads it;
- the sharpen amount is resolved here;
- which section owns despeckle depends on the family.

## Section coverage

Copying edits between photos (`render::edits::Scope::apply`) lists each section's fields by hand, and nothing checks that every field belongs somewhere: `prevent_color_clipping` is copied by no section. A test states that each field of `Settings` belongs to exactly one section or is named as belonging to none. The table of sections keyed by step belongs to items 2 and 3.

## Deferred

Considered and set aside until real work needs them:

- Method objects with a build function for each sensor-side step, typed family state for joins, and conditions for steps whose position depends on scale.
- Checking data types between steps; the graph already checks connections.
- A DNG bake-or-describe flag for every method; DNG export keeps its fixed split.
- Declaring each node input as a function of named controls. A declared list is not checked against a closure's body, and cache keys already follow node parameters.
- A live plan computed up front. Classic prepares a stage's parameters only when the stage is reached, so malformed metadata fails there.
- One helper for the families' checkpoint macros. They return different types, and only two lines each would be shared.
- Inspection lists read from the built graph. Merrill's list repeats its build's conditions; reading one policy value from both, as Classic's `Route` does, is the simpler fix.

## Order

Each slice is proved byte-identical against the build before it, including renders with shared edits.

1. The handover: the shared function and one cut. Before plan items 5 to 8. Re-entry through the family and the DNG trait split go with items 5 to 8.
2. Section coverage test.
3. Resolved settings, with plan item 2.
