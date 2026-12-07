---
summary: "Classic highlight restoration uses immutable original saturation provenance, ordered donor statistics, and clipped-neighborhood conditioning before despeckle."
kind: reference
status: accepted
implementation: conforming
---

# Highlight restoration

## Requirements

These requirements define the default **Classic** mode. The selectable [Color field choices](./color-field.md) have their own reconstruction, original-sample reliability, and shared donor tuning. All share the enable checkbox. Disabling highlights preserves settings. Method switches preserve Classic threshold and shared donor tuning. The Classic threshold has no effect on Color field.

- The GPU **must** restore clipped-layer color and condition highlight neighborhoods using the reference Merrill algorithm after camera repair and before despeckle.
- Native saturation provenance **must** come from original camera run/index maps, not processed-pixel clipping. Original metadata, samples, and retained artifacts **must** remain immutable. Reduced previews follow the [working-grid clipping contract](./small-previews.md) with pooled original clipping evidence.
- At native resolution the operation **must** remove isolated flags, construct the reference multi-layer 5×5 neighborhood map, accumulate blue/green donor ratios in original row-major order, fill the quantized correction table as the reference does, and apply its blue correction and brightness/neighborhood neutralization. Reduced previews retain original clipping evidence on their working grid and scale spatial support to that grid.
- In Speed, Merrill Classic highlight restoration may sample the donor table on a power-of-two grid with up to 1,048,576 candidate sites. Each cell contributes its center sample, clamped at the image edge. The working grid still determines the resolution of clipping evidence and correction. Quality evaluates every candidate site.
- The work rectangle and automatic exposure-derived threshold **must** follow camera metadata. A manual threshold offset **must** scale that threshold by `2^EV`, accept −2 to +2 EV, and default to Auto. Manual 0 **must** match Auto; +1 doubles the threshold and delays brightness-dependent neutralization. Donor selection, blue correction, and the 1000-code transition width **must** remain unchanged.
- Restoration **must** default on with an independent shared GUI/CLI switch. The Merrill GUI must present a Highlights enable checkbox beside the method dropdown under Corrections. The Threshold row below is an automatic row with no enable checkbox. Both rows share one parameter group. Disabling Highlights keeps its method and threshold controls visible but disabled. Classic camera controls retain their supported Highlights toggle. Auto **must** follow the shared [automatic-row rule](./editor-workflow.md#automatic-rows), keeping the threshold editable. Disabling recovery **must** preserve the selected Auto/manual value. The tone Highlights slider **must** remain a separate tone adjustment.
- Inspection **must** expose restored sensor layers and original clipping-neighborhood density. Density-only inspection **must** avoid calibration, camera repair, WB/color preparation, and donor statistics.

## Implementation and evidence

`highlight.layers` retains restored calibrated layers; `highlight.density` is a scalar 0–1 neighborhood fraction. Their processing/storage meanings remain independent of display. Density uses original saturation metadata only, including when Color field is selected. It is not Color field's continuous reliability or donation map. Shared settings expose `highlight_restoration` and `highlight_threshold_ev`, where null selects Auto and a number stores the relative EV offset. CLI switches are `--highlight-restoration`, `--no-highlight-restoration`, and `--highlight-threshold EV|auto`. Omitted fields in older sidecars keep Auto. TIFF and DNG technical processing share this setting. The [threshold plan](../../plans/archived/highlight-threshold.md) records implementation checks and photographic review.

GPU donor compaction and stable integer counting-sort preserve each correction bin's original row-major donor subsequence without photographic readback. Parallel bins use ordered float32 recurrences, then the reference table filling. Rank scratch is reused for bin labels only after original compaction finishes. Parallel isolated-flag removal is equivalent to sequential in-place removal: any connected pair preserves both flags, so only originally isolated flags can disappear. [Highlight tests](../../crates/foveonic/src/nodes/sensor/highlight_test.rs) check recorded restoration and density, connectivity, original flags independent of processed values, blue correction, borders, and immutable inputs. Density-only tests verify stage-local execution and retained ownership.

Donor bins use the floor of the exact ratio between the existing rounded float32 numerator and denominator. Integer significand comparisons distinguish true boundaries from nearby values whose rounded products coincide. Classification happens once during histogram construction. Stable scatter preserves that decision, so the correction-table recurrence consumes each bin's ordered range without classifying its donors again. Boundary tests include adjacent floats and donors found in an original photograph, with independently computed expected bins.

The [performance pass](../../plans/archived/pipeline-performance.md) reduces cluster matching and donor accumulation while preserving byte-identical all-enabled results on six originals. Donor grouping uses two extra full-sensor-sized integer buffers and four additional GPU passes, without additional host synchronization in unprofiled rendering; the owner accepted the implemented photographic results. Broader camera/high-ISO coverage remains unverified.

Reduced clipping flags are decoded directly from the same camera maps onto covered working cells. A cell retains the union of its original per-layer flags, with the same edge padding as its numerical samples. Standard recovery needs no averaged original-code image to rediscover clipping. Its numerical input remains the ordinary mean of calibrated layers. Native flag connectivity and recovery arithmetic remain unchanged.
