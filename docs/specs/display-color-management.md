---
summary: "Display colors follow each image's declared encoding and the host monitor's active profile."
kind: reference
status: accepted
implementation: incomplete
---

# Display color management

Photographic display must honor the image's declared RGB primaries and transfer function and use the host monitor's active profile as its final destination. The entire window must have one correctly declared presentation space, including its UI, viewport, navigator and browser images. Moving the window between monitors must allow the host to apply each monitor's selected profile. This must preserve usable colors outside sRGB on capable displays.

The first implementation targets macOS. Other platforms follow the [host adapter direction](#other-hosts) below and keep an explicit sRGB fallback until it is implemented. Keep macOS 15 compatibility. Source profile selection applies to all supported camera architectures. Embedded previews and rendered previews must retain their gamut until presentation, rather than clipping to sRGB before caching. Cached assets must remain independent of a particular monitor.

Color management is a display operation. Keep photographic tone mapping, exposure, saved edits, scopes and TIFF/DNG processing independent of the monitor. Use the existing photographic rendering rather than adding AgX or another scene-to-display tone mapper. This effort provides SDR colors without introducing HDR photographic rendering or increased reference-white brightness.

The managed macOS window uses a floating-point window tagged with an extended sRGB encoding. Shader transfer must match that declaration. macOS performs the final display-profile conversion. A small pinned egui-wgpu patch selects the surface format. The owner accepted the visible gamut difference in the native probe and approved enabling the managed path in the application. Validate saturated colors, neutral ramps, alpha compositing and UI appearance. Use a correctly tagged sRGB surface when floating presentation is unavailable.

The application settings must offer Monitor, sRGB, Adobe RGB and ProPhoto RGB (ROMM) display-gamut choices, defaulting to Monitor. Monitor preserves colors for the host's selected display profile. The other choices limit photographic colors to their named gamut before the same host conversion. This is a viewing preference shared by viewport, navigator and browser previews. It must persist independently of photo edits and update without RAW processing, cache regeneration or changes to exports. Cached previews must retain their gamut regardless of the current viewing choice.

## Other hosts

This section records the owner-approved design for Windows, Linux and the browser ([issue #5](https://github.com/hank-bond/foveonic/issues/5)). The evidence behind it lives in the [plan](../../plans/display-color-management.md#host-adapters-and-issue-5).

Each platform host adapter answers two questions for the window's current monitor. First, what the window can be tagged as, and whether the system then converts it to the monitor profile. Second, when the system does not convert, which destination profile the app converts to. Together the answers form one presentation value: surface format, tag and optional destination profile. The app re-evaluates it on events only, never by polling: at start, when the window moves to another monitor, when the display configuration changes (the monitor's size or the window's scale), when the window regains focus, and when the Display profile setting changes. Each evaluation is a one-shot background task, and the LUT is rebuilt only when the profile changed. A profile changed while the app keeps focus is picked up at the next of these events.

- macOS: floating extended sRGB. macOS converts.
- Windows: floating scRGB where the surface offers it, otherwise untagged sRGB. With Advanced Color active for the monitor (Auto Color Management or HDR), Windows converts. Under HDR the app places scRGB white at the user's SDR white level. Otherwise the app converts to the monitor's profile. That is the per-monitor WCS default in the scope the user chose (`WcsGetUsePerUserProfiles`), with `GetICMProfileW` only as a fallback. When Windows does not report the monitor's Advanced Color state, the app converts nothing, since Windows may convert, and the setting shows why.
- Wayland: the app never creates a color-management surface object itself. It chooses the color space through wgpu, and the Vulkan driver owns the surface's description. The app may read preferences through `get_surface_feedback`. Floating scRGB is deferred until the app scales it to the compositor's SDR white, as under Windows HDR (see [known limits](#known-limits)).
- Linux: no automatic destination profile, except the `_ICC_PROFILE` root-window profile on X11. There is no per-compositor detection.
- Browser: the canvas color space. The browser converts.

A Display profile setting lets the user choose an ICC file. It applies only while the host does not convert, and then takes precedence over the profile the host reports. When the host converts, the setting says that the system manages color. On Linux it notes that it should stay empty when the desktop already applies the monitor profile, as KDE Plasma does.

When nothing converts to the monitor, a one-time notice says so. It applies when the host does not convert, found no destination profile, and the Display profile setting is empty. In practice that is Wayland, X11 without `_ICC_PROFILE`, or a Windows monitor without Advanced Color and without an assigned profile. The condition comes from the presentation answer, not from desktop detection. While the notice is pending, the Settings button takes a yellow attention tint, as the Log button turns red for unread errors. Inside Settings, a callout above the Display profile setting reads:

> **Colors may look too strong on some screens**
>
> Foveonic can't read your screen's color profile on this system. If photos look more saturated here than in other apps, choose your screen's profile file (.icc or .icm) below.
>
> If your desktop already applies one (KDE Plasma does), leave this empty.

The last line shows on Linux only.

Its Got it button dismisses it. Choosing a profile also dismisses it. Dismissals persist in the app settings, so the notice never returns. Settings notices share one mechanism that the Settings button reflects, and this is the only one so far.

All hosts share one composition and one final full-window pass. The composition stays encoded extended sRGB in a floating texture, which keeps egui's UI blending. macOS and the browser present it directly. On other hosts the final pass applies a 3D LUT built with moxcms when a destination profile is set, then encodes for the surface tag.

### Known limits

- X11 reads only the first screen's `_ICC_PROFILE`. A window on a second monitor gets the first monitor's conversion.
- HDR switched on or off (Win+Alt+B) while the app keeps focus is noticed at the next focus or monitor event, like any profile change.
- Wayland presents 8-bit sRGB, so colors outside sRGB are clipped there until the floating scRGB path lands.
