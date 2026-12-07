---
summary: "Integrate ICC-derived display limits, managed macOS presentation and gamut-preserving previews."
---

# Display color management

Implements [display color management](../docs/specs/display-color-management.md). The owner approved macOS first, accepted the native probe's visible gamut difference, and requested integration with Monitor, sRGB, Adobe RGB and ProPhoto RGB (ROMM) application viewing choices.

- [x] Inspect the pinned and newest egui-wgpu presentation APIs.
- [x] Preserve attribution and isolate the backend patch from photographic processing.
- [x] Validate native floating-window creation, its color-space tag, extended photographic samples and unchanged UI compositing.
- [x] Owner accepted the native probe's visible gamut difference.
- [ ] Review monitor/profile changes and run on macOS 15 hardware.
- [x] Preserve embedded and rendered preview gamut without binding caches to a monitor.
- [x] Use one presentation contract for viewport, navigator, browser and UI, with an sRGB fallback.
- [x] Verify numerical conversion, native presentation, macOS 15 API availability and unchanged export code.
- [x] Provide a concrete opt-in experiment for owner review and run repository checks.

## Findings

The project pins egui-wgpu 0.31.1 and wgpu 24. The newest documented egui-wgpu 0.37.0 still exposes only presentation mode and frame latency through its surface configuration. Its native painter derives the default color space rather than exposing a caller-selected one. Upgrading alone does not supply the required application hook. See the [current surface configuration](https://docs.rs/egui-wgpu/0.37.0/egui_wgpu/struct.SurfaceConfig.html) and [native painter](https://github.com/emilk/egui/blob/0.37.0/crates/egui-wgpu/src/winit.rs).

Before this work, the preview decoder and disk previews normalized to bounded sRGB RGB8. The viewport shader also clipped after converting photographic RGB to sRGB. Both boundaries lost out-of-gamut colors before the host can display them. RAW working buffers remain floating point and retain their declared primaries.

The pinned Metal backend advertises RGBA16Float surfaces and enables extended-range content for that format. It leaves the layer color-space property to the client. The implementation tags the actual CAMetalLayer and matches shader transfer to the tag. Apple's [color-management guidance](https://developer.apple.com/library/archive/technotes/tn2313/_index.html) and [Metal layer color space](https://developer.apple.com/documentation/quartzcore/cametallayer/colorspace) describe the compositor contract. A floating format alone is insufficient.

## Upstream color and blending discussions

The owner supplied [egui #2712](https://github.com/emilk/egui/issues/2712) and [#8283](https://github.com/emilk/egui/issues/8283). These identify separate contracts: declaring the surface color space, converting image primaries and transfer functions, and handling blending and premultiplied alpha. Managed sRGB correctness does not itself provide a wider output gamut.

[PR #2071](https://github.com/emilk/egui/pull/2071) deliberately selected gamma-space UI blending for text appearance. [PR #7311](https://github.com/emilk/egui/pull/7311), merged for egui 0.32, later changed texture filtering and native-texture expectations. The unmerged [PR #1765](https://github.com/emilk/egui/pull/1765) and issue #8283 explain why applying a transfer directly to premultiplied RGB can produce dark fringes. Selecting the existing linear shader alone would alter the UI's compositing and is not a sufficient patch.

The revised first experiment uses RGBA16Float tagged as extended gamma-encoded sRGB, retaining egui's existing shaders and UI blending. Photographic sampling remains in linear light and transfer encoding happens only at presentation. Verify the native extended transfer numerically before relying on negative encoded components. This preserves the approved floating-window design while testing a smaller backend change. A linear-window alternative needs explicitly correct alpha conversion or a separate final composition pass.

A local CoreGraphics check converted extended linear sRGB to extended encoded sRGB at eight inputs from -0.4 to 1.4, including both sides of the transfer knee. Native results matched a sign-preserving sRGB transfer within 0.00000012. Both named spaces are available since macOS 10.12. This validates the extended encoding math, not the complete window/compositor path.

[wgpu #10013](https://github.com/gfx-rs/wgpu/issues/10013) reproduced unmanaged Metal colors, and [PR #10286](https://github.com/gfx-rs/wgpu/pull/10286) merged an explicit sRGB-layer tag on September 29, 2026. This validates checking actual layer metadata rather than assuming that an sRGB texture format declares its color space. It does not establish the behavior of every earlier wgpu version. Screenshots must preserve or interpret their own ICC profile, and native color comparisons should use a color-managed reference or Digital Color Meter configured for the intended space.

## First experiment

The first experiment used an opt-in managed path with the normal app launch. A standalone `managed_color_probe` example compares retained Adobe RGB colors with their sRGB-clipped counterparts and a neutral ramp. Its preference storage is isolated. Run it with `cargo run --offline -p foveonic-gui --example managed_color_probe`.

The native probe opened an RGBA16Float surface and verified that its actual CAMetalLayer retained the extended sRGB tag. Two GPU tests exercise the photographic shader's negative out-of-sRGB components and egui's half-transparent white over white. Both passed. Managed and default Merrill Smart smoke runs each completed twelve native frames covering overview, viewport detail, full refinement and editing. Float screenshot readback converts to ordinary bounded sRGB8 for the existing capture interface. These captures validate interaction and UI appearance, not physical wide-gamut display matching.

At the first experiment checkpoint, only main-viewport RAW colors retained their gamut. Browser, cached and navigator previews still used their sRGB representations. The owner subsequently approved the application integration described below. SDK availability checks place the native color-space APIs below macOS 15, but this experiment has not run on macOS 15 or multiple monitors. Photographic processing and TIFF/DNG export code are unchanged.

Workspace tests, strict all-target Clippy, formatting, documentation generation/checks and artwork tests pass. The vendored source comparison limits changes to format selection and float screenshot capture. That initial patch retained upstream UI shaders and renderer. The application integration adds the extended transfer and shared gamut uniform described below.

## Application integration

Managed macOS presentation is enabled by default after owner acceptance of the probe. Known embedded primaries are retained as RGB16. Optional valid ICC profiles normalize to ROMM RGB16. Preview companions use lossless Deflate TIFF with a declared color space. Selection metadata and preview companion versions reject older sRGB-only assets. Native photographic textures retain linear extended sRGB, including negative components. Their filtering happens before the final sign-preserving transfer. The backend shader extension leaves nonnegative UI colors and alpha policy unchanged.

The application display-gamut preference defaults to Monitor, with sRGB, Adobe RGB and ProPhoto RGB (ROMM) limits. One shared WGSL function applies the chosen limit in the viewport and egui's native-image path. Navigator preparation and disk previews retain full gamut. Changing the preference updates presentation uniforms and redraws existing textures, with no photographic request or cache invalidation. On platforms or surfaces using the sRGB fallback, physical output remains bounded by that fallback.

## Cleanup decisions

The application owns named display choices and obtains all primary and gamut matrices from the existing export ICC colorants. The backend patch now accepts generic matrices, with no camera or photographic preset knowledge. Viewport and native preview presentation share the same matrix-and-limit function. Colors inside the selected gamut are preserved, rather than stretched to fill it. Bounded sRGB fallback limits after gamut mapping so its viewport and native previews agree.

Managed presentation is the normal platform path, removing the experimental environment switch and optional display-host state. Display-asset transfer functions live with preview pixels, independently of TIFF export recipes. Keep the native color probe as an explicit developer diagnostic for physical display checks.

Retain RGBA16Float window and preview textures because signed extended components preserve wide colors while supporting linear photographic interpolation and existing UI blending. Retain RGB16 lossless TIFF preview companions because they avoid repeated lossy encoding and preserve gradient precision with existing dependencies. Their larger byte count remains subject to the existing cache budget and LRU policy. Native RAM previews stay bounded to two larger previews and 256 thumbnails.

Before the generic-transform cleanup, native Merrill Smart completed twelve checkpoints, native Quattro display switching completed seven checkpoints, and a bundled Merrill run completed all four gamut choices across eight frames. All display-switch reports retained the same photographic and thumbnail revision. The bundle and executable both target macOS 15.0. Cross-monitor and macOS 15 runtime checks remain manual acceptance work.

After cleanup, six focused GPU tests passed, covering photographic mapping, native preview filtering, UI transparency, navigator diagnostics and gamut-preserving preview readback and caching. The rebuilt native bundle completed eight display checkpoints across all four gamut choices, retaining the same photographic and thumbnail revision. Workspace tests, strict all-target Clippy, formatting, documentation and artwork checks passed.

## Host adapters and issue 5

[Issue #5](https://github.com/hank-bond/foveonic/issues/5) reports a more saturated preview than exports on a Windows 10 wide-gamut panel with a DisplayCAL profile. On Windows and Linux the app writes plain sRGB to an untagged surface and nothing converts it to the monitor profile. The owner approved the [host adapter direction](../docs/specs/display-color-management.md#other-hosts). This section tracks its first step: a probe and answers to the open questions.

- [x] Add the `presentation_probe` example, which reports the host's presentation options and shows test patches.
- [x] Run it on Windows (`gaming-box-win`) with Auto Color Management off. Attempt to turn it on.
- [x] Run it on Linux Wayland (`media-box`, Plasma 6.6.6, NVIDIA 595.71.05) with `WAYLAND_DEBUG=client`, with and without `FOVEONIC_PROBE_SURFACE=scrgb`, and confirm who owns the surface's color description. See [Wayland probe](#wayland-probe).
- [x] Confirm Advanced Color behavior on a Windows display where Auto Color Management activates. Done on a virtual monitor (see [Host checks](#host-checks)).
- [x] Agree the next slice with the owner.

### Probe

Run `cargo run --release -p foveonic-gui --example presentation_probe`. It uses the app's wgpu instance, so Windows runs DX12 with the packaged compiler. Copy `dxcompiler.dll` and `dxil.dll` beside the example, as for the app. `FOVEONIC_PROBE_SURFACE=scrgb` requests RGBA16Float in linear extended sRGB, and `extended-srgb` requests it in encoded extended sRGB. On Wayland, `FOVEONIC_PROBE_WAYLAND_TAG=scrgb` or `srgb` then attaches that description to the window. That ends the connection with `surface_exists` if the Vulkan driver already describes the surface. `FOVEONIC_PROBE_REPORT` names a file for the JSON report and `FOVEONIC_DISPLAY_PROBE_EXIT_MS` closes the window. Run with `WAYLAND_DEBUG=client` to see which color-management requests the Vulkan driver sends.

The rows show sRGB colors, Adobe RGB colors kept, the same colors clipped to sRGB and a neutral ramp. Rows 2 and 3 differ only where presentation keeps colors outside sRGB. Compare row 1 against the same colors in a color-managed viewer to see whether anything converts the window to the monitor profile.

### Findings so far

Windows, from `gaming-box-win` (Windows 11 26H2, RTX 3090 driver 610.88, DX12, the 3840x2160 dummy display). Auto Color Management was off, as found:

- Advanced Color reports supported, HDR supported and wide color supported, with SDR as the active mode. DXGI reports the output as sRGB (`G22_NONE_P709`) with primaries wider than sRGB from the EDID.
- The DX12 surface offers RGBA16Float only as linear extended sRGB (scRGB). wgpu 30 configures it with `SetColorSpace1(G10_NONE_P709)`, without checking support first (`wgpu-hal` `dx12/mod.rs` `map_surface_color_space` and `Surface::configure`). The probe configured it without error. macOS takes encoded extended sRGB instead, so the Windows float path needs its own linear encoder. egui writes gamma-encoded values to any non-sRGB target, so its UI on an scRGB surface needs the planned final pass.
- The profile APIs disagree. `GetICMProfileW` returned `rtings-icc-profile.icm` ("Odyssey G80SD external", not sRGB primaries), which is associated with a different, disconnected monitor. The dummy display has no association, and both `WcsGetDefaultColorProfile` and `ColorProfileGetDisplayDefault` in its system scope report none. The adapter should prefer the per-monitor WCS answer and not trust `GetICMProfileW` alone.
- Turning Auto Color Management on through `DisplayConfigSetDeviceInfo` (`SET_WCG_STATE`) from the unelevated desktop session returned `ERROR_ACCESS_DENIED`. It set the user-enabled flag but the display stayed in SDR mode and DXGI stayed sRGB. The flag was turned back off. The refusal came from a running screen saver, which held the input desktop; with it ended, the same request switches modes (see [Host checks](#host-checks)).

Linux, from source. The sources and versions are recorded with each point:

- Mesa's Vulkan WSI binds `wp_color_manager_v1` whenever the compositor offers it (since Mesa 25.1, MR !32038). For an sRGB swapchain it creates a `wp_color_management_surface_v1` on the app's own `wl_surface` when the compositor advertises sRGB primaries with the deprecated `srgb` transfer function. Releases up to 26.3 bind protocol version 1, where compositors may still advertise it. Since 26.2 it holds that object from swapchain creation, without setting a description for sRGB. Any other swapchain color space also creates one. Mesa has no switch to turn this off. wgpu cannot request the `PASS_THROUGH` color space, Mesa's only exception.
- So on GNOME 48 and later, KWin 6.3.2 to 6.4 and Hyprland, a second `get_surface` from the app would be the fatal `surface_exists` error. KWin 6.5 and later and Sway do not advertise `srgb`, so Mesa leaves sRGB windows alone there. The color description of a window belongs to the Vulkan driver whenever the swapchain color space is not plain sRGB. The app should request a color space through wgpu and let the driver describe the surface, and use only `get_surface_feedback`, which has no exclusivity rule, to read preferences.
- Mesa offers `EXTENDED_SRGB_LINEAR` when the compositor advertises sRGB primaries, `ext_linear` and `extended_target_volume`. RGBA16Float appears when the compositor offers the matching DRM formats.
- NVIDIA's own Wayland WSI contains the color-management interfaces from the 595 branch (absent in 580.95.05, present in 595.58.03). Whether it describes sRGB swapchains is unknown. `media-box` runs 595.71.05, so the pending run answers this.
- KWin implements the protocol since 6.3.2 with `parametric`, `windows_scrgb`, `extended_target_volume` and set-primaries and set-luminances features, without ICC. When the user selects an ICC profile for an output, KWin converts every window, described or not, to it. It never sends the profile to clients (no `icc_file`) and does not set `_ICC_PROFILE` for Xwayland.
- Mutter implements the protocol since GNOME 48. It uses a selected ICC profile only for its calibration curves and does not convert windows to it. It does not expose the profile either.
- winit 0.30.13 and wgpu 30.0.2 create no color-management objects.

### Decisions

The owner approved three design points on 2026-12-06. They are recorded in the [specification](../docs/specs/display-color-management.md#other-hosts).

- Wayland: the app never calls `get_surface`. It chooses the color space through wgpu, scRGB float where offered, and the Vulkan driver owns the surface description. `get_surface_feedback` may read preferences.
- Linux profile source: none by default, plus the manual Display profile setting with a note to leave it empty where the desktop applies the monitor profile (KDE Plasma). No per-compositor detection. X11 also reads `_ICC_PROFILE`.
- Windows profile source: the per-monitor WCS default in the scope from `WcsGetUsePerUserProfiles`. `GetICMProfileW` stands in only when WCS fails. WCS reporting no association (`ERROR_FILE_NOT_FOUND`) means no profile, because the probe showed `GetICMProfileW` naming another monitor's profile.

### Presentation slice

- [x] Vendored egui-wgpu: optional `final_pass`. egui composes into a per-viewport texture, and the client's pass draws it into the surface or capture. `RenderState::surface_format` names the surface. Linear scRGB captures read back as sRGB8.
- [x] `display::Presentation` (surface format, tag, `convert_to`) and `display::Status` for the settings. macOS and the browser report that the system converts and skip the final pass, so their output is unchanged.
- [x] Final pass: decode the composition, convert to Rec. 2020 sRGB-encoded coordinates, look up a 33-point moxcms LUT (relative colorimetric), then encode for the tag. scRGB and sRGB formats take linear values, other formats encoded ones.
- [x] Event-driven evaluation: a one-shot background task at start, on a monitor, display configuration or setting change, and when the window regains focus. It builds the profile and keeps it while the file is unchanged. Frame code compares inputs and reads a finished answer only. This replaced a 2 s polling thread at the owner's request. A profile changed while the app keeps focus is not picked up until the next event, which the owner accepted.
- [x] Windows: float scRGB preferred, Advanced Color (`GET_ADVANCED_COLOR_INFO_2` mode, or the older HDR flag) means Windows converts, otherwise the WCS or fallback profile. Under HDR, scRGB 1.0 is 80 nits, so the pass scales linear output to the user's SDR white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`). When the display path cannot be found, the Advanced Color state is unknown. The app then reports that and does not convert, which avoids converting twice.
- [x] Linux: the manual setting, plus `_ICC_PROFILE` in X11 sessions. The surface stays 8-bit until the Wayland float path runs on `media-box`.
- [x] Display profile setting: file chooser, Clear, "Color is managed by the system" when the host converts, and the Linux note.
- [x] Settings notices: a persisted, dismissible notice that tints the Settings button yellow. The only notice so far appears when nothing converts to the monitor and the setting is empty.
- [x] Tests: LUT neutral ramp and sRGB red against Adobe RGB, evaluation precedence, caching and event triggers, the settings notice's condition, dismissal and Settings tint, GPU final-pass checks for untagged, scRGB and converted output, and display smoke steps that apply an Adobe RGB profile and compare screenshot saturation.
- [x] Windows build, workspace tests and display smoke on `gaming-box-win` (Auto Color Management off, dummy display without a profile).
- [x] Windows HDR and Auto Color Management on a display where they activate: the virtual monitor that `gaming-box-win`'s GUI jobs open on.
- [x] Linux build, workspace tests, standard GUI correctness tests and the display and white-balance smokes on `media-box`.
- [x] After the change to event-driven evaluation, the Windows display, white-balance, multi, advanced-color and direct-color smokes, the workspace tests and the standard GUI correctness tests passed on `gaming-box-win`. The same four pick smokes had failed in the change gate on the polling version and then passed on this one. The cause was not isolated.
- [ ] Wayland float scRGB. The [probe](#wayland-probe) shows the driver offers and describes it, but places scRGB 1.0 at 80 nits below a 203-nit reference white, so the app needs an SDR white scale there, as under Windows HDR. Needs an owner decision and a visual check.

### Wayland probe

`media-box`, 2026-12-06, KWin 6.6.6, NVIDIA 595.71.05, on the dummy display. Four runs: default surface, default with `FOVEONIC_PROBE_WAYLAND_TAG=srgb`, `FOVEONIC_PROBE_SURFACE=scrgb`, and scRGB with the `scrgb` tag.

- The surface offers RGBA16Float with `EXTENDED_SRGB_LINEAR`, and RGB10A2 with `BT2100_PQ`. The scRGB request configured RGBA16Float in linear extended sRGB.
- KWin advertises `wp_color_manager_v1` version 1 with parametric descriptions, `windows_scrgb`, `extended_target_volume`, set-primaries and set-luminances, transfer functions gamma 2.2, PQ, ext-linear and BT.1886, and no `srgb` transfer function and no ICC. Both outputs and the window's preferred description are sRGB primaries, gamma 2.2, 200-nit reference.
- With the default sRGB swapchain the Vulkan stack only queries the color manager. It creates no surface object, and the probe's own `get_surface` with an sRGB description succeeded.
- With scRGB the Vulkan stack creates the window's `wp_color_management_surface_v1` itself and sets a parametric description: sRGB primaries, ext-linear, luminances 0, 80 and 203 nits. A second `get_surface` from the probe then ended the connection with `surface_exists`. So the driver owns the surface's description for scRGB, as the decision assumed, and the app must not call `get_surface`.
- Those luminances put scRGB 1.0 at 80 nits under a 203-nit reference white, so unscaled UI white would show at about 40% of the desktop's white. The Wayland float path needs the SDR white scale the Windows HDR path has. This was not checked visually.

### Host checks

The display smoke now also assigns its Adobe RGB profile to the window's monitor through the host, after clearing the Display profile setting, and removes it again (`monitor-profile`, `monitor-profile-removed`). Between each change and its check the smoke reports the window losing and regaining focus in the frame's input, which starts the evaluation as a person's switch to the system's color settings and back would. The test desktops cannot be relied on to hand real focus back: on `gaming-box-win` a screen saver held the input desktop, so no window was in the foreground, and the app never got focus back from a second window or after being minimized (a minimized window also stops the smoke). The assignment is undone on drop, so a failed check that unwinds restores the host. A process killed from outside leaves it until the next run puts it back (Recovery, below).

- Windows (`gaming-box-win`, 2026-12-06): the per-user WCS default, without an administrator. The smoke writes `foveonic-display-check-adobe-rgb.icc` into the color directory, which users may add files to and delete their own from, switches the monitor to per-user profiles and associates the file. `InstallColorProfileW` rejected the moxcms profile (`ERROR_INVALID_PARAMETER`), and association needs the file in the color directory. Afterwards it disassociates, restores the per-user flag and deletes the file. `WcsDisassociateColorProfileFromDevice` reports `ERROR_PROFILE_NOT_ASSOCIATED_WITH_DEVICE` although it removes the association, so the smoke reads the default back instead. The app picked the profile up without the Display profile setting (chroma ratio 0.718 against the baseline, as for the setting) and dropped it after removal (ratio 1.0). The host was back to no association and system-wide scope after every run, including one that failed and unwound.
- X11: the new `smoke-display-x11` job runs the display smoke with `WAYLAND_DISPLAY` removed, so on `media-box` the window opens through the session's Xwayland on the dummy display. The smoke sets `_ICC_PROFILE` on the root window and restores it after. The app converted to it (ratio 0.718) and stopped after removal (ratio 1.0). An earlier run in which a second window really took the focus and gave it back on closing also passed on X11.
- Wayland and macOS assign nothing; the two steps record no assignment and assert an unchanged screenshot.
- Test outputs keep one state (owner, 2026-12-06). Every output change on `media-box` re-initialises the NVIDIA HDMI link, which moves PipeWire's default sink and pauses the owner's TV. Tests own the test outputs' configuration, and nothing puts it back. On `media-box` the coordinator's setup hook aligns the plug at the start of each run, changing only what differs, and keeps `HDMI-A-5` at 3840x2160@30, scale 2, with the smoke's Adobe RGB test profile as its ICC profile, and fails if KWin does not report that state afterwards. Its teardown no longer returns the plug to 1080p, and the smoke no longer changes an output profile. The hook, not the smoke, owns the state: the acceptance runner drops `FOVEONIC_GUI_SMOKE_` variables from the host's environment and gives each run its own home, so the app could neither learn the output's name nor keep its profile file in one place. (Catalog jobs later gained `environment`, and records moved outside the home, but the plug's state still belongs to the host.) moxcms stamps the encoding time into a profile's header, so the test profile's date is zeroed and a unit test encodes it twice a second apart. The host's copy was exported from it once (written by `adobe_rgb()`, 528 bytes); export it again if the test profile changes.
- Test windows on named monitors (2026-12-07). KWin opens a new window on the active output, the TV `DP-4`, and the host script that moved Foveonic windows to the plug acted only after they showed, so GUI jobs there showed on the TV at least briefly. A KWin window rule (Force screen) placed X11 windows but not Wayland toplevels. The app now opens on a monitor that `--display` or `FOVEONIC_DISPLAY` names ([GUI workspace](../docs/specs/gui-workspace.md)): borderless fullscreen on it before the first frame, since Wayland places a fullscreen window on the output it asks for but gives clients no position. The registry's `display` names each host's test monitor (`HDMI-A-5`, `VDD by MTT`), and the coordinator passes it to GUI jobs. Proven on `media-box` under Wayland and X11 with the move script unloaded (KWin listed the window fullscreen on `HDMI-A-5`; whole-desktop captures showed only the owner's video on `DP-4`) and on `gaming-box-win` (`\\.\DISPLAY10`, [1792,0,1920,1080]). The change gate passed on `gaming-box-win` with every GUI job there. On `media-box` only `smoke-scopes` failed: its `viewport-resize` step asked a fullscreen window for 1200x800, which Wayland ignores, and leaving fullscreen made KWin answer with the window's first size. The step now leaves fullscreen and asks for its size until it has it; the window stayed on `HDMI-A-5`. Comparisons (latency) do not open on the test monitor (2026-12-07): a base built before `--display` cannot follow them there, and matched geometry with the previous release and the recorded baselines comes first. Move them onto it once both compared builds honour `--display`, that is once 0.11 is the base.
- Wayland end to end (`media-box`, KWin 6.6.6, NVIDIA 595). With an ICC profile on an output, KWin converts every window on it, described or not, and the app gets no host answer there, so it must not convert: its screenshot stays unchanged, which the smoke asserts. Whether KWin's conversion really reaches the screen could not be shown in pixels. Spectacle and KWin's `ScreenShot2` capture before the output transform: the window's chroma was 56.539 with and without the profile. A DRM probe showed that with the profile only the CRTC's `GAMMA_LUT` changed, slightly (a near-identity gray curve), with no CTM and no plane color properties, so KWin converts in its compositing shader into the scanout buffer, and reading that buffer needs root, which the session does not have. A screen-cast portal capture needs consent in the owner's TV session and was not tried. What is shown instead: KWin reports the profile on the output after the setup hook, and the [probe](#probe) run with an earlier profile showed the output's and the window's preferred descriptions taking that profile's primaries. KWin's conversion on screen is applied, not measured.
- moxcms (0.8) writes Bradford's cone matrix where an ICC profile's `chad` tag belongs. KWin undoes the adaptation with it and read the test profile's red primary as (0.553, 0.421). The smoke's test profile now carries the D65-to-D50 adaptation matrix instead. Other consumers of moxcms-written profiles may need the same fix.
- Windows Advanced Color (`gaming-box-win`, 2026-12-06): `scripts/setup_tests.py --virtual-display --install` installed the Virtual Display Driver, whose monitor (`VDD by MTT`) reports HDR and wide color support with its default settings. The registry's `display` names that monitor, so every GUI job there opens on it. When a launch names its monitor, the display smoke runs the display check there and then, with the Display profile set, switches Auto Color Management on, off and HDR on through `DisplayConfigSetDeviceInfo` (`SET_WCG_STATE`, `SET_HDR_STATE`), with a focus change after each. It switches both modes off again at the end, also on drop. Results:
  - Auto Color Management: Windows converts, the app drops the Display profile and the screenshot is unchanged (chroma ratio 1.006), so nothing converts twice.
  - SDR with the setting: the app converts (0.724, as the setting's own step). The monitor carries Windows' default sRGB profile, so the baseline counts as converted; this step asserts the drop and the match with the setting's step.
  - HDR: Windows converts, the app does not, and it scales to the SDR white level (3.0, 240 nits). The app's screenshot holds the scaled scRGB (ratio 1.18), so the check compares what Windows presents instead. The smoke captures the window's area of the monitor through DXGI desktop duplication in half floats, which is linear scRGB after Windows' own conversion, divides it by the SDR white level and encodes it as sRGB. Against the desktop captured at the baseline, Auto Color Management gives 1.007, SDR with the setting 0.726 (the app's conversion, shown unconverted by Windows), and HDR with the Display profile set 1.007, within 0.03 of unchanged. HDR with the setting cleared must match HDR with it set within 0.01 (both 1.007), so the setting changes nothing that Windows shows under HDR. A second conversion would show as the SDR step's 0.726.
  - Recovery: each host change is recorded before it is made where it lasts as long as the change, because test runners give each run its own home and temporary folder: in the app's storage folder on Windows (`%APPDATA%\foveonic\data`), since a WCS association stays with the user, and in `$XDG_RUNTIME_DIR/foveonic` on Linux, since an X11 root property ends with the session. The record is deleted once the change is undone. A run first puts back what a record names, then continues. The smoke's `host-abandoned` step assigns the profile, switches HDR on and forgets both, as a killed process would. `host-recovered` must then put back exactly those two and leave no record. On `gaming-box-win` a process killed by `Stop-Process -Force` once HDR was on left HDR on, and one killed while the profile was assigned left the per-user association, the profile file and both records. The next coordinator run put each back, reported it in its evidence (`recovered`), and passed, with the registry's associations as before.
  - Windows refuses mode switches (`ERROR_ACCESS_DENIED`) while a screen saver holds the input desktop, as Mystify did on `gaming-box-win` after five idle minutes. That host's registry `gui_prefix` ends a screen saver without a password and keeps the display awake for each GUI job.

### Review cleanup

An independent review of the display code (2026-12-07) found it coherent and listed fixes the owner approved.

- [x] Unknown Windows state converts nothing. When neither the display path nor an Advanced Color query answers, the evaluation's `system_converts` is `None`. The Display profile is then not applied, and the Settings notice does not ask for one.
- [x] One stored evaluation. `Status` holds the surface (`Presentation`) and `Option<Evaluation>`, `None` until the host answers. The copied fields, `answered` and the second comparison are gone. `HostAnswer` names its three cases (converts, does not convert with a profile, unknown), and every host returns one.
- [x] The sRGB fallback note shows only where the host offers a floating surface the window did not get (macOS and Windows), not in the browser. It and the viewport ask `Target::extended()`.
- [x] Wayland answers that it does not convert and found no profile. X11's root-window profile is read by one function.
- [x] The LUT upload writes straight into the mapped buffer. A comment notes that a profile's `vcgt` calibration curves are deliberately left to the system.
- [x] Smoke-only Win32 code (finding a monitor by name, moving the window, switching Advanced Color modes) lives in the smoke's test monitor.
- [x] Names: `RenderState::surface_color_space`, `monitor::HostQuery`, `Target::extended`, and the log's `composition_encoding`.
- [ ] Skip the final pass when it changes nothing. See below.

#### When the final pass is needed

- Windows always needs it. The surface takes linear scRGB, while egui and the viewport write gamma-encoded extended sRGB so that egui's UI blending stays as on macOS. The pass decodes every pixel, and under HDR scales it to the SDR white level. Dropping it would mean blending the UI in linear light, which the design rejected.
- macOS and the browser have no pass.
- On Linux the surface is 8-bit, and while nothing converts the pass only clips the floating composition to it. Skipping it there needs egui and the app's paint callbacks to draw into either the floating composition or the 8-bit surface, switching at run time, because egui-wgpu builds its pipelines for one format at start. That is a second format path through egui-wgpu, the viewport and the navigator. The alternative, an 8-bit composition on Linux, keeps one format, but clips colors outside sRGB before a profile conversion. Either needs an owner decision.
- What a skip would save: the composition texture, 8 bytes per window pixel (66 MB at 3840x2160), and one full-window draw per painted frame. An idle window paints nothing.
- Not yet measured. `coordinate.py compare` needs trusted timing and the Unix scenario driver, so `gaming-box-win` cannot compare and macOS has no pass to remove. `media-box` can compare the app against a build that presents without the pass.

### Discoveries

A 33-point LUT spaced by the sRGB curve misses sRGB red's zero green and blue by about 0.04 when the output is gamma-encoded Adobe RGB. That is about 0.001 in linear light, so the tests compare saturated colors in light. Neutrals stay within 0.002 encoded.
