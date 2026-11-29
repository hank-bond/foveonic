---
summary: "The static foveonic.app website is a placeholder that links to releases and source."
---

# Website

The [publish workflow](../.github/workflows/site.yml) deploys this folder to GitHub Pages at `foveonic.app` when it changes on `main`. The page is a placeholder until the owner designs the site. The workflow adds the app's logo from `crates/foveonic-gui/assets/`, so keep one copy there, and publishes the README screenshot as `screenshots/workspace.png` for the Linux AppStream metadata. Files under `.well-known/` are published as written.
