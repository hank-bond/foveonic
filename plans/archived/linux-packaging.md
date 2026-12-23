---
summary: "Package the Linux app as a desktop application through a tarball, Nix flake, AppImage and Flathub under one app ID."
status: archived
---

# Linux packaging

The distribution work has separate build, verification and publication steps. Publication still needs owner approval. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

The Linux build runs on Wayland and X11 with Vulkan. CI builds a `.tar.gz` on Ubuntu 22.04 (glibc 2.35) through [`linux-test.yml`](../../.github/workflows/linux-test.yml). The binary links only libc, libm, libstdc++ and libgcc_s and loads graphics libraries at run time. This plan makes it install and launch like a desktop application.

## Decisions

- The Linux desktop identity is `app.foveonic.Foveonic`, the reversed `foveonic.app` domain the owner controls. Flathub verifies it through `https://foveonic.app/.well-known/org.flathub.VerifiedApps.txt`, served from [`site/`](../../site/AGENTS.md). The window's Wayland app ID, desktop entry, AppStream metadata and icon names all use it, so the desktop can match a window to its entry.
- Storage keeps `APP_ID` (`foveonic`). eframe would otherwise name its window-state folder after the window ID, so the app passes eframe its file in the preferences storage folder.
- Packages share one install layout: `bin/foveonic-gui` and `share/{applications,metainfo,icons/hicolor/512x512/apps,licenses/app.foveonic.Foveonic}`. [`install-desktop-files.sh`](../../crates/foveonic-gui/assets/linux/install-desktop-files.sh) installs everything but the binary for every package and resizes the 1024-pixel `icon.png` at build time instead of checking in a copy. The tarball is for testers: it runs from wherever it is extracted. Menu integration comes from the AppImage, Flatpak and Nix packages, which control their launch paths. A desktop entry in `~/.local` would depend on `~/.local/bin` being on the session's `PATH`, which many sessions lack.
- Order: shared groundwork, then the Nix flake, AppImage, and Flathub.
- Releases get the same [packaged GUI verification](../../docs/releases.md#publish-manually) on Linux as on macOS and Windows, run on the NixOS test machine through `appimage-run`.

## Slices

1. Groundwork
   - [x] Set the window ID to `app.foveonic.Foveonic` and give eframe its storage file explicitly.
   - [x] Add the desktop entry and AppStream metadata, validated in CI.
   - [x] Package the tarball in the shared layout.
   - [x] Attach the Linux archive to draft releases alongside the macOS and Windows archives.
2. Nix flake
   - [x] [`flake.nix`](../../flake.nix) builds the package from `Cargo.lock`, installs the shared layout and wraps the binary with the run-time graphics libraries. Its development shell replaces the hand-made environment on the NixOS test machine.
   - [x] [`nix.yml`](../../.github/workflows/nix.yml) builds the package on each push to a `release/**` branch, like the other test workflows; the first run passed.
   - [ ] Push CI builds to the `foveonic` Cachix cache once the owner adds `CACHIX_AUTH_TOKEN`, and advertise the cache in the flake's `nixConfig` so `nix run` downloads instead of compiling.
3. AppImage
   - [x] [`linux-test.yml`](../../.github/workflows/linux-test.yml) builds it from the archive's staged layout with `appimagetool` 1.9.1 and the `type2-runtime` 20251108 static runtime, both pinned by checksum, and checks `--help`. Releases attach it beside the archive.
   - [x] Run the CI-built AppImage on the NixOS test machine through `appimage-run`: the native workspace smoke check and the packaged GUI verifier with `--launcher appimage-run` passed.
   - [x] The AppImage catalog's test rejected 0.10.0: on its Ubuntu 22.04 runner winit could not load `libxkbcommon-x11.so.0`, and the name contained "linux". From 0.11.0 the AppImage bundles `libxkbcommon`, `libxkbcommon-x11` and `libxcb-xkb`, found through the binary's RPATH, and is named `Foveonic-X.Y.Z-x86_64.AppImage`. [`check-appimage-starts.sh`](../../crates/foveonic-gui/assets/linux/check-appimage-starts.sh) repeats the catalog's start test offline on a bare Ubuntu 22.04 with the catalog's X and graphics packages; `linux-test.yml` runs it on every AppImage build. It failed on the 0.10.0 release with the catalog's error and passed with the libraries added.
   - [ ] After the 0.11.0 release, the owner asks the catalog to `/retest`.
4. Flatpak and Flathub
   - [x] [`app.foveonic.Foveonic.yml`](../../crates/foveonic-gui/assets/linux/app.foveonic.Foveonic.yml) builds this checkout offline on the Freedesktop 26.08 runtime with the Rust and LLVM 22 extensions. `--filesystem=host` lets Foveonic browse folders, save edits beside photographs and import from memory cards, which the file-chooser portal cannot provide; darktable uses the same permission.
   - [x] [`flatpak.yml`](../../.github/workflows/flatpak.yml) generates the crate sources from `Cargo.lock` with a pinned `flatpak-cargo-generator`, builds a test bundle and runs Flathub's linter on the manifest and the build, on each push to a `release/**` branch.
   - [x] The CI bundle, installed into an isolated user Flatpak directory on the NixOS test machine, selected the RTX 3050 and passed the native workspace smoke check.
   - [x] AppStream metadata carries the screenshot, branding colors, supported controls, minimum display length and release links Flathub expects. The website publishes the screenshot as PNG.
   - [ ] Submit after the first release that contains the Linux fixes (0.10.0 or later; v0.9.3 cannot start on Wayland). The owner forks `flathub/flathub`, branches from `new-pr`, and adds a copy of the manifest whose source is a `git` entry with that release's `tag` and `commit`, plus `FOVEONIC_BUILD_REVISION` set to the commit, and the `cargo-sources.json` generated from that tag's `Cargo.lock`. The pull request targets `new-pr`; reviewers will ask why the app needs host file access. Keep the Flathub manifest identical to the one here except its source entry, and add a release step that updates its tag, commit and `cargo-sources.json`.
   - [ ] After acceptance, add the token from Flathub's developer portal to `site/.well-known/org.flathub.VerifiedApps.txt` to verify `foveonic.app`.

## Findings

- winit on Wayland re-applies the compact loading size as the maximum when the window becomes resizable, and KWin answers unsetting modes the window never had with that compact size. Both are handled in `startup.rs`.
- The render thread must finish releasing GPU objects before the process exits, or NVIDIA's exit handlers crash it. `rendering::Worker` joins the thread on drop.
- GitHub's Ubuntu runner has no GPU; Mesa's lavapipe serves the numerical tests, as WARP does on Windows.
- NixOS cannot run the generic binary directly; patching its interpreter and library path, or a Nix package, is required.
- Ubuntu 22.04's AppStream 0.15 rejects the `<developer>` tag and `vcs-browser` link Flathub expects, so CI validates the desktop files on Ubuntu 24.04.
- winit's X11 backend loads `libX11`, `libX11-xcb`, `libXcursor`, `libXi`, `libxkbcommon` and `libxkbcommon-x11` at run time, so `ldd` on the binary lists none of them. Desktops get the others through their toolkits and graphics drivers, but GTK does not pull in `libxkbcommon-x11` or its `libxcb-xkb`. A bare Ubuntu image lacks `libXcursor` too, so the start check installs the catalog's own X and graphics packages rather than testing a system no desktop resembles.
- The flake package passed the native workspace smoke check on the NixOS test machine. Nix on other distributions does not see the host's GPU driver without a wrapper such as nixGL, so the flake targets NixOS.
