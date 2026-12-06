---
summary: "The static foveonic.app website is a placeholder that links to releases and source; the browser app is published beside it under /try/."
---

# Website

The [publish workflow](../.github/workflows/site.yml) deploys this folder to GitHub Pages at `foveonic.app` when it changes on `main`. The page is a placeholder until the owner designs the site. The workflow adds the app's logo from `crates/foveonic-gui/assets/`, so keep one copy there, and publishes the README screenshot as `screenshots/workspace.png` for the Linux AppStream metadata. Files under `.well-known/` are published as written. It also builds the browser app from the latest published release into `try/`, so the app is served at `foveonic.app/try/`; keep `try/` free in this folder. Publishing a release runs the workflow too, so `/try/` follows releases.
