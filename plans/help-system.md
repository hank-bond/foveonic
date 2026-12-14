---
summary: "Rebuild control help as one source per control: a sentence on hover, folded detail, a guide link, generated facts and owner-reviewed text."
---

# Help system

**Next** — Check the help work against the current control descriptions and separate reviewed text from drafts.

**Review goal** — Each control in scope has one source, checked facts and links, and an explicit owner review outcome.

Implements [structure and authorship](../docs/specs/photographic-help.md#structure-and-authorship-owner-2026-12-06). The owner approved the direction on 2026-12-06 after the help-writing research. Short text comes first; the website guide follows.

## Slices

- [ ] **1. One source and the folded popover.** Help text moves from `help.rs` into files that the app embeds and the website can read. Popovers show the sentence, a More control that unfolds the rest, and a Learn more link. A generated fact sheet per control (range, default, Auto source, DNG placement, cameras and methods, what bypasses it) sits beside the text. Checks fail on missing help and broken links, and warn when a control's facts change after its text was last reviewed.
- [ ] **2. Short text for every control.** Draft each control's sentence and folded detail from its fact sheet, simply and in a friendly voice, and fix the known errors (Shadow limit shows the Neutralize shadows text; Dehaze implies Auto is the default; the Noise checkbox text is incomplete; Merrill noise says "either" for three methods; unused keys). A review page shows every control with its facts and draft so the owner can edit and approve.
- [ ] **3. Example images.** A picker page lets the owner choose photographs, crops and variants for each comparison through the existing renderer and manifests.
- [ ] **4. Website guide.** The owner writes tutorials, tips and explanations. Reference pages render the same per-control text. Static site tool to be chosen.

## Findings

- Research report: `.local/help-research/index.html` (ranked examples: Blender's per-control manual links, darktable's fixed module structure, Apple Photos' one-sentence slider descriptions, MDN's prose beside generated facts; Photoshop's animated hover help as the counter-example).
