---
summary: "The static foveonic.app website is a placeholder that links to releases and source; the browser app is published beside it under /try/ (latest release) and /canary/ (main)."
---

# Website

The [publish workflow](../.github/workflows/site.yml) deploys this folder to GitHub Pages at `foveonic.app` when it changes on `main`. The page is a placeholder until the owner designs the site. The workflow adds the app's logo from `crates/foveonic-gui/assets/`, so keep one copy there, and publishes the README screenshot as `screenshots/workspace.png` for the Linux AppStream metadata. Files under `.well-known/` are published as written. It also builds the browser app from the latest published release into `try/` and from `main` into `canary/`, so they are served at `foveonic.app/try/` and `foveonic.app/canary/`; keep both names free in this folder. Publishing a release runs the workflow too, and so does any push to `main` that changes the app.
