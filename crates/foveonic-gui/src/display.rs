//! Declares the window's presentation: its encoding, whether the host converts it to the monitor profile, and the profile the app converts to otherwise.

use eframe::{egui_wgpu, wgpu};
use foveonic::source::Result;
use std::sync::Arc;

// Explicit paths keep the submodules where they are when the managed color
// probe example includes this file.
#[path = "display/final_pass.rs"]
mod final_pass;
#[cfg(any(windows, linux, test))]
#[path = "display/monitor.rs"]
mod monitor;
#[cfg_attr(
    any(macos, browser),
    allow(dead_code, reason = "these hosts convert themselves")
)]
#[path = "display/profile.rs"]
mod profile;
#[cfg(linux)]
#[path = "display/wayland.rs"]
mod wayland;
#[cfg(windows)]
#[path = "display/win32.rs"]
pub(crate) mod win32;
#[cfg(linux)]
#[path = "display/x11.rs"]
pub(crate) mod x11;
pub use final_pass::FinalPass;
pub use profile::Profile;

/// The surface egui-wgpu configured: its format and color-space tag.
#[derive(Clone, Debug)]
pub struct Presentation {
    pub format: wgpu::TextureFormat,
    pub color_space: wgpu::SurfaceColorSpace,
}

/// macOS and Windows always request a floating surface, and the browser
/// presents sRGB by design for now. Linux requests one only where the Wayland
/// compositor can take the window's description (`configure`). Its 8-bit
/// surface elsewhere is its expected presentation, not a fallback.
const FLOATING_SURFACE: bool = cfg!(any(macos, windows));

impl Presentation {
    /// The app requested a floating surface, which keeps colors outside sRGB,
    /// but did not get one.
    pub fn srgb_fallback(&self) -> bool {
        FLOATING_SURFACE && !Target::for_format(self.format).extended()
    }
}

/// The answer for the window's monitor: whether the host converts the window
/// to the monitor profile, and the profile the app converts to otherwise.
#[derive(Clone, Debug)]
pub struct Evaluation {
    /// `None` while the host's state is unknown. The app then converts
    /// nothing, since the host may convert too.
    pub system_converts: Option<bool>,
    /// The scRGB value of SDR white. Windows HDR puts scRGB 1.0 at 80 nits,
    /// below the user's SDR white level.
    pub sdr_white: f32,
    pub convert_to: Option<Arc<Profile>>,
    /// Why a chosen or reported profile is not applied, or why the monitor's
    /// profile is unknown.
    pub error: Option<String>,
}

/// Nothing known and nothing converted.
impl Default for Evaluation {
    fn default() -> Self {
        Self {
            system_converts: None,
            sdr_white: 1.,
            convert_to: None,
            error: None,
        }
    }
}

/// Profiles are the same when they are one build, so the painter keeps its LUT.
impl PartialEq for Evaluation {
    fn eq(&self, other: &Self) -> bool {
        let same_profile = match (&self.convert_to, &other.convert_to) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_profile
            && self.system_converts == other.system_converts
            && self.sdr_white == other.sdr_white
            && self.error == other.error
    }
}

/// What the settings show about presentation.
#[derive(Clone, Debug)]
pub struct Status {
    pub presentation: Presentation,
    /// `None` until the host has answered. Until then nothing is known to be
    /// missing.
    pub evaluation: Option<Evaluation>,
}

impl Status {
    /// The host has answered that it does not convert, and the app converts
    /// colors to no profile either.
    pub fn converts_nothing(&self) -> bool {
        matches!(
            self.evaluation,
            Some(Evaluation {
                system_converts: Some(false),
                convert_to: None,
                ..
            })
        )
    }

    /// Nothing converts, and the host could not say which profile the monitor
    /// has or named one that is unusable. A monitor without an assigned
    /// profile is sRGB, which is known.
    pub fn profile_unknown(&self) -> bool {
        self.converts_nothing()
            && self
                .evaluation
                .as_ref()
                .is_some_and(|evaluation| evaluation.error.is_some())
    }
}

/// Uniform layout shared by the photographic viewport and its shader tests.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ViewParams {
    pub(crate) rotation: [[f32; 4]; 2],
    pub(crate) rect: [f32; 4],
    pub(crate) circle: [f32; 4],
    /// Texture pixels per display pixel in XY and photographic filter strength in Z.
    pub(crate) sampling: [f32; 4],
    pub(crate) options: [f32; 4],
    pub(crate) primaries: [[f32; 4]; 3],
    pub(crate) color_transform: egui_wgpu::ColorTransform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The fragment shader supplies ordinary encoded sRGB.
    SrgbEncoded,
    /// An sRGB attachment encodes the shader's linear output.
    SrgbLinear,
    /// The floating attachment retains extended, encoded sRGB.
    ExtendedSrgbEncoded,
}

#[cfg(test)]
#[path = "display_test.rs"]
pub(crate) mod tests;

impl Target {
    pub fn for_format(format: wgpu::TextureFormat) -> Self {
        if format == wgpu::TextureFormat::Rgba16Float {
            Self::ExtendedSrgbEncoded
        } else if format.has_srgb_suffix() {
            Self::SrgbLinear
        } else {
            Self::SrgbEncoded
        }
    }
    /// Whether the attachment keeps colors outside sRGB.
    pub fn extended(self) -> bool {
        self == Self::ExtendedSrgbEncoded
    }
    fn encoding(self) -> &'static str {
        match self {
            Self::SrgbEncoded => "encoded sRGB",
            Self::SrgbLinear => "linear input to sRGB attachment",
            Self::ExtendedSrgbEncoded => "extended encoded sRGB",
        }
    }
}

/// `composition` is the format egui draws into, which is the surface's own
/// unless a final pass presents it.
fn display_context(
    composition: wgpu::TextureFormat,
    surface: wgpu::TextureFormat,
    color_space: wgpu::SurfaceColorSpace,
) -> serde_json::Value {
    serde_json::json!({"surface_format":format!("{surface:?}"),
        "color_space":format!("{color_space:?}"),
        "composition_format":format!("{composition:?}"),
        "composition_encoding":Target::for_format(composition).encoding()})
}

#[derive(Debug, PartialEq, Eq)]
enum FailureChange {
    Unchanged,
    Failed,
    Recovered,
}

fn failure_change(previous: &mut Option<String>, current: Option<&str>) -> FailureChange {
    if previous.as_deref() == current {
        return FailureChange::Unchanged;
    }
    *previous = current.map(str::to_owned);
    if current.is_some() {
        FailureChange::Failed
    } else {
        FailureChange::Recovered
    }
}

/// Puts the app's queue operations in the queue order of the engine that
/// shares the display device. It holds the engine's priority gate once the
/// engine starts. Before then nothing else uses the queue.
#[derive(Clone, Default)]
pub struct QueueOrder(
    std::sync::Arc<foveonic::platform::sync::OnceLock<std::sync::Arc<foveonic::priority::Gate>>>,
);

impl QueueOrder {
    pub fn attach(&self, gate: std::sync::Arc<foveonic::priority::Gate>) {
        let _ = self.0.set(gate);
    }

    /// Runs a queue operation of the app in the engine's queue order, so the
    /// engine does not charge its GPU time to its own work. Before the engine
    /// starts, nothing else uses the queue.
    pub fn outside_engine<T>(&self, operation: impl FnOnce() -> T) -> T {
        match self.0.get() {
            Some(gate) => gate.outside_engine(operation),
            None => operation(),
        }
    }
}

/// macOS presents floating extended sRGB, which it converts. Windows and
/// Linux compose the same way into a texture, and the final pass presents it,
/// converting to a profile when the host does not. Windows prefers a floating
/// scRGB surface. On Wayland, where the compositor can take the description
/// the app gives the window, the window is a floating pass-through surface:
/// the Vulkan driver then describes nothing, and the app describes it as
/// linear extended sRGB (`wayland::describes_floating`). Elsewhere Linux keeps
/// the ordinary 8-bit surface.
pub fn configure(
    mut config: egui_wgpu::WgpuConfiguration,
    queue_order: &QueueOrder,
    final_pass: &FinalPass,
) -> egui_wgpu::WgpuConfiguration {
    let queue_order = queue_order.clone();
    config.on_queue_operation = Some(std::sync::Arc::new(move |operation: &mut dyn FnMut()| {
        queue_order.outside_engine(operation)
    }));
    if FLOATING_SURFACE {
        config.preferred_framebuffer_format = Some(wgpu::TextureFormat::Rgba16Float);
        config.preferred_color_space = if cfg!(macos) {
            // The viewport and egui write encoded sRGB, extended beyond 0..1.
            wgpu::SurfaceColorSpace::ExtendedSrgb
        } else {
            wgpu::SurfaceColorSpace::ExtendedSrgbLinear
        };
    }
    #[cfg(linux)]
    if wayland::describes_floating() {
        config.preferred_framebuffer_format = Some(wgpu::TextureFormat::Rgba16Float);
        config.preferred_color_space = wgpu::SurfaceColorSpace::PassThrough;
    }
    if cfg!(any(windows, linux)) {
        config.final_pass = Some(final_pass.configuration());
    }
    config
}

pub struct Host {
    status: Status,
    #[cfg(any(windows, linux))]
    final_pass: FinalPass,
    last_refresh_error: Option<String>,
    #[cfg(macos)]
    platform: macos::LayerColor,
    #[cfg(any(windows, linux))]
    evaluator: monitor::Evaluator,
    /// Whether the window had focus last frame. Regaining it re-evaluates,
    /// since the person may have changed display settings meanwhile.
    #[cfg(any(windows, linux))]
    focused: bool,
}

impl Host {
    pub fn new(cc: &eframe::CreationContext<'_>, final_pass: FinalPass) -> Result<Self> {
        Self::initialize(cc, final_pass).map_err(|error| {
            foveonic::support::reported_error(
                "display.initialize",
                error,
                foveonic::support::OperationContext::default(),
            )
        })
    }

    fn initialize(cc: &eframe::CreationContext<'_>, final_pass: FinalPass) -> Result<Self> {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("missing display device")?;
        let format = render_state.target_format;
        let presentation = Presentation {
            format: render_state.surface_format,
            color_space: render_state.surface_color_space,
        };
        let context = display_context(format, presentation.format, presentation.color_space);
        foveonic::support::update_context("display", context.clone());
        let fallback = presentation.srgb_fallback();
        foveonic::support::event(
            if fallback {
                foveonic::support::Level::Warning
            } else {
                foveonic::support::Level::Info
            },
            "display.presentation",
            if fallback {
                "Using sRGB presentation"
            } else {
                "Display presentation selected"
            },
            context,
        );
        #[cfg(macos)]
        let mut platform = macos::LayerColor::new(Target::for_format(format).extended())?;
        #[cfg(macos)]
        platform.refresh(cc)?;
        let status = Status {
            presentation,
            // macOS and the browser convert. Elsewhere an evaluation answers.
            evaluation: cfg!(any(macos, browser)).then(|| Evaluation {
                system_converts: Some(true),
                ..Default::default()
            }),
        };
        #[cfg(any(macos, browser))]
        let _ = final_pass;
        #[cfg(any(windows, linux))]
        let evaluator =
            monitor::Evaluator::new(host_query(cc, &status.presentation)?, cc.egui_ctx.clone());
        Ok(Self {
            status,
            #[cfg(any(windows, linux))]
            final_pass,
            last_refresh_error: None,
            #[cfg(macos)]
            platform,
            #[cfg(any(windows, linux))]
            evaluator,
            #[cfg(any(windows, linux))]
            focused: true,
        })
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// On macOS, wgpu sets the layer's color space on every surface
    /// configuration. Checking each frame reports a configuration that
    /// disagrees. ColorSync handles monitor changes itself. On Windows and
    /// Linux, an evaluation answers for the current monitor and setting.
    pub fn refresh(
        &mut self,
        context: &eframe::egui::Context,
        frame: &eframe::Frame,
        profile: Option<&std::path::Path>,
    ) -> Result<()> {
        #[cfg(macos)]
        let result = self.platform.refresh(frame);
        #[cfg(any(windows, linux))]
        let result = self.evaluate(context, frame, profile);
        #[cfg(any(macos, browser))]
        let _ = (context, profile);
        #[cfg(browser)]
        let result: Result<()> = {
            let _ = frame;
            Ok(())
        };
        let message = result.as_ref().err().map(ToString::to_string);
        match failure_change(&mut self.last_refresh_error, message.as_deref()) {
            FailureChange::Failed => {
                if let Err(error) = &result {
                    foveonic::support::report_error(
                        "display.refresh",
                        error.as_ref(),
                        foveonic::support::OperationContext::default(),
                    );
                }
            }
            FailureChange::Recovered => foveonic::support::event(
                foveonic::support::Level::Info,
                "display.recovered",
                "Display color management recovered",
                serde_json::Value::Null,
            ),
            FailureChange::Unchanged => (),
        }
        result
    }
}

#[cfg(any(windows, linux))]
impl Host {
    /// Re-evaluates when the setting, the window's monitor or the display
    /// configuration changes, or the window regains focus, and gives the
    /// painter the answer. Host queries and profile reads run on a task.
    fn evaluate(
        &mut self,
        context: &eframe::egui::Context,
        frame: &eframe::Frame,
        profile: Option<&std::path::Path>,
    ) -> Result<()> {
        #[cfg(windows)]
        let monitor = window_monitor(frame)?;
        // X11's profile belongs to the root window, whichever monitor shows it.
        #[cfg(linux)]
        let monitor = {
            let _ = frame;
            0
        };
        let (focused, display) = context.input(|input| {
            let viewport = input.viewport();
            let size = viewport.monitor_size.unwrap_or_default();
            let scale = viewport.native_pixels_per_point.unwrap_or_default();
            (
                viewport.focused.unwrap_or(true),
                [size.x.to_bits(), size.y.to_bits(), scale.to_bits()],
            )
        });
        let regained_focus = focused && !self.focused;
        self.focused = focused;
        let inputs = monitor::Inputs {
            manual: profile.map(std::path::Path::to_path_buf),
            monitor,
            display,
        };
        let Some(evaluation) = self.evaluator.refresh(inputs, regained_focus)? else {
            return Ok(());
        };
        if self.status.evaluation.as_ref() != Some(&evaluation) {
            foveonic::support::event(
                foveonic::support::Level::Info,
                "display.profile",
                "Display profile changed",
                serde_json::json!({"system_converts": evaluation.system_converts,
                    "sdr_white": evaluation.sdr_white,
                    "profile": evaluation.convert_to.as_ref().map(|p| &p.description),
                    "error": &evaluation.error}),
            );
            self.final_pass
                .set(evaluation.convert_to.clone(), evaluation.sdr_white);
            self.status.evaluation = Some(evaluation);
        }
        Ok(())
    }
}

/// The monitor that evaluations answer for.
#[cfg(windows)]
pub fn window_monitor(window: &impl raw_window_handle::HasWindowHandle) -> Result<isize> {
    match window.window_handle()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(handle) => Ok(win32::monitor(handle.hwnd.get())),
        _ => Err("Win32 window required for display color".into()),
    }
}

#[cfg(windows)]
fn host_query(
    cc: &eframe::CreationContext<'_>,
    presentation: &Presentation,
) -> Result<monitor::HostQuery> {
    let _ = (cc, presentation);
    Ok(Arc::new(win32::query))
}

/// Whether the window is an X11 window, rather than a Wayland one.
#[cfg(linux)]
pub fn is_x11(window: &impl raw_window_handle::HasWindowHandle) -> Result<bool> {
    use raw_window_handle::RawWindowHandle;
    Ok(matches!(
        window.window_handle()?.as_raw(),
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)
    ))
}

/// X11 sessions read the root window's profile. Wayland sessions ask the
/// compositor which description it prefers for the window, after describing a
/// pass-through window, which only Wayland gets.
#[cfg(linux)]
fn host_query(
    cc: &eframe::CreationContext<'_>,
    presentation: &Presentation,
) -> Result<monitor::HostQuery> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let floating = presentation.color_space == wgpu::SurfaceColorSpace::PassThrough;
    match (cc.display_handle()?.as_raw(), cc.window_handle()?.as_raw()) {
        // The surface was chosen floating because a Wayland compositor
        // answered, so an X11 window here has no one to describe it.
        (RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_), _) if floating => {
            Err("a pass-through surface needs a Wayland window".into())
        }
        (RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_), _) => Ok(Arc::new(|_| x11::query())),
        // SAFETY: the window outlives the evaluator that owns the query,
        // which joins its last task when the app drops it.
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
            Ok(unsafe { wayland::host_query(display.display, window.surface, floating) }?)
        }
        _ => Err("X11 or Wayland window required for display color".into()),
    }
}

#[cfg(macos)]
mod macos {
    use super::Result;
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject},
    };
    use objc2_core_foundation::CFString;
    use objc2_core_graphics::{kCGColorSpaceExtendedSRGB, kCGColorSpaceSRGB, CGColorSpace};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Checks that the window's Metal layer presents in the color space the
    /// display encoding needs. wgpu sets the layer's color space each time it
    /// configures the surface; this only reports a layer that disagrees.
    pub(super) struct LayerColor {
        name: &'static CFString,
        extended: bool,
    }
    impl LayerColor {
        pub fn new(extended: bool) -> Result<Self> {
            // SAFETY: Named spaces are process-lifetime constants. Both names
            // are available since macOS 10.12, below our macOS 15 minimum.
            let name = unsafe {
                if extended {
                    kCGColorSpaceExtendedSRGB
                } else {
                    kCGColorSpaceSRGB
                }
            };
            Ok(Self { name, extended })
        }

        pub fn refresh(&mut self, window: &impl HasWindowHandle) -> Result<()> {
            let RawWindowHandle::AppKit(handle) = window.window_handle()?.as_raw() else {
                return Err("AppKit window required for Metal color matching".into());
            };
            let thread = AnyClass::get(c"NSThread").ok_or("NSThread unavailable")?;
            // SAFETY: NSThread's class method has no object-lifetime requirement.
            let main: bool = unsafe { msg_send![thread, isMainThread] };
            if !main {
                return Err("window color checks require the main thread".into());
            }
            let class = AnyClass::get(c"CAMetalLayer").ok_or("CAMetalLayer unavailable")?;
            // SAFETY: The borrowed AppKit handle keeps this NSView alive during
            // this call. AppKit layer access is confined to the main thread.
            let layer = unsafe {
                let view = handle.ns_view.as_ptr().cast::<AnyObject>();
                let root: *mut AnyObject = msg_send![view, layer];
                find_metal(root, class)
            }
            .ok_or("Metal presentation layer unavailable")?;
            // SAFETY: find_metal returned a live layer owned by this window.
            let matches = unsafe {
                let actual: *const CGColorSpace = msg_send![layer, colorspace];
                match CGColorSpace::name(actual.as_ref()) {
                    Some(name) => &*name == self.name,
                    // A layer without a color space treats its contents as sRGB.
                    None => actual.is_null() && !self.extended,
                }
            };
            if !matches {
                return Err("Metal layer presents in an unexpected color space".into());
            }
            Ok(())
        }
    }

    /// The borrowed layer tree must belong to a live NSView on the main thread.
    unsafe fn find_metal(layer: *mut AnyObject, class: &AnyClass) -> Option<*mut AnyObject> {
        if layer.is_null() {
            return None;
        }
        // SAFETY: The caller guarantees live AppKit objects and main-thread access.
        unsafe {
            let matches: bool = msg_send![layer, isKindOfClass: class];
            if matches {
                return Some(layer);
            }
            let children: *mut AnyObject = msg_send![layer, sublayers];
            if children.is_null() {
                return None;
            }
            let count: usize = msg_send![children, count];
            for index in 0..count {
                let child: *mut AnyObject = msg_send![children, objectAtIndex: index];
                if let Some(found) = find_metal(child, class) {
                    return Some(found);
                }
            }
            None
        }
    }
}
