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
- Wayland: where the compositor offers color management (`wp_color_manager_v1`, staging protocol color-management-v1), the app asks through `get_surface_feedback` which image description the compositor prefers for its window, on its own connection, at start and on each evaluation event. A preferred ICC profile, or primaries other than sRGB, means the compositor converts the window to that description, as KWin from Plasma 6.3.2 does to an output's ICC profile, so the host converts, like macOS. A preferred sRGB description means the compositor treats the screen as sRGB whatever profile it has, as Mutter (GNOME) does, which applies a profile only as calibration curves, and reportedly sway without an output profile and older Hyprland. Then nothing converts and the monitor's profile is unknown, so the notice shows and the Display profile applies. Without the global the answer is the same. A failed query leaves the host's state unknown. Where the compositor also offers parametric descriptions with the sRGB primaries and the extended linear transfer function, as KWin from Plasma 6.3.2, Mutter from GNOME 48 and Hyprland advertise, and sway where its renderer lists that transfer function, and the surface offers `Rgba16Float` with the pass-through color space (`SurfaceColorSpace::PassThrough`), the window is floating and the app describes it itself: it creates the window's color-management surface (`get_surface`) and sets a parametric description of linear extended sRGB at the default luminances, with the perceptual intent. With the pass-through color space the Vulkan driver creates no color-management surface of its own, so the app's is the window's only one. The protocol's default luminances put reference white at 80 nits, the value 1, so the final pass writes SDR white at 1, unscaled, and the compositor shows it at its own SDR white. The final pass decodes the composition for this window with a pure 2.2 power, as KWin and Mutter decode 8-bit sRGB windows, so its tones match the desktop's other windows. Windows-scRGB would put white at 2.5375 and Mutter does not offer it. The compositor is asked once at start, on a short connection of its own, because the answer chooses the surface before the window draws. Elsewhere, including X11, the window stays 8-bit sRGB with the conversion rules above. A floating window that cannot be described is an error, since the compositor would read its linear values as sRGB.
- Linux: no automatic destination profile, except the `_ICC_PROFILE` root-window profile on X11. Wayland is told apart by the protocol global, not by the compositor's name.
- Browser: the canvas color space. The browser converts.

A Display profile setting lets the user choose an ICC file. It applies only while the host does not convert, and then takes precedence over the profile the host reports. When the host converts, the setting says that the system manages color. When the host assigns the monitor no profile, as Windows and X11 can, the monitor is sRGB, as every color-managed app treats it, and the setting says that the screen has no color profile assigned so colors are shown as sRGB. On Windows it adds where to assign one: Settings > System > Display > Color profile. On Linux it notes that it should stay empty when the desktop already applies the monitor profile.

When the app cannot tell which profile the monitor has, a one-time notice says so. It applies when the host does not convert, cannot say which profile the monitor has, and the Display profile setting is empty. In practice that is a Wayland compositor without color management, or a host whose profile could not be read. A monitor without an assigned profile gets no notice. The condition comes from the presentation answer: the host answers that it does not convert with an error in place of a usable profile, and the evaluation keeps that error. While the notice is pending, the Settings button takes a yellow attention tint, as the Log button turns red for unread errors. Inside Settings, a callout above the Display profile setting reads:

> **Colors may look too strong on some screens**
>
> Foveonic can't tell which color profile your screen uses, so photos are shown as sRGB. If they look more saturated here than in other apps, choose your screen's profile file (.icc or .icm) below.
>
> If your desktop already applies one, leave this empty.

The last line shows on Linux only.

Its Got it button dismisses it. Choosing a profile also dismisses it. Dismissals persist in the app settings, so the notice never returns. Settings notices share one mechanism that the Settings button reflects, and this is the only one so far.

On each platform, the window's tones match how the system decodes its other sRGB windows (owner, 2026-12-08). The final pass decodes for the Wayland pass-through window with a pure 2.2 power, and with the sRGB curve on Windows and for linear sRGB formats. macOS presents encoded extended sRGB, which it decodes itself. All hosts share one composition and one final full-window pass. The composition stays encoded extended sRGB in a floating texture, which keeps egui's UI blending. macOS and the browser present it directly. On other hosts the final pass applies a 3D LUT built with moxcms when a destination profile is set, then encodes for the surface tag.

### Known limits

- X11 reads only the first screen's `_ICC_PROFILE`. A window on a second monitor gets the first monitor's conversion.
- HDR switched on or off (Win+Alt+B) while the app keeps focus is noticed at the next focus or monitor event, like any profile change.
- X11 always presents 8-bit sRGB, and so does Wayland where the compositor offers no parametric extended linear sRGB description or the surface offers no floating pass-through format. There, colors outside sRGB survive only a conversion the app makes. A compositor that converts the window itself gets them clipped to sRGB.
- The floating Wayland window is checked only on KWin 6.6 with NVIDIA's driver. Mutter, Hyprland and sway support comes from their sources, and Mutter's default luminances for the description were not read.
- The protocol leaves colors outside the described primaries undefined unless the compositor supports target volumes beyond them. KWin and Mutter process them as values beyond 0..1 in their linear blending; that they reach the screen has not been measured.
- A Wayland compositor that prefers a description other than sRGB for the window is trusted to convert to it. Only KWin's conversion has been checked on a host. A compositor that converts to a profile with near-sRGB primaries but reports sRGB gets the notice, and a chosen Display profile would convert a second time, slightly.
- A window moved to another output of the same size is re-evaluated at the next focus change.
- KDE Plasma 6.0 to 6.2 apply output ICC profiles without offering `wp_color_manager_v1`. There the notice shows, and a chosen Display profile would convert twice. The Linux note asks to leave the setting empty when the desktop applies the profile.
