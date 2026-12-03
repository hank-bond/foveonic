//! Declares the window's display encoding and checks that its native Metal layer presents in the matching color space.

use eframe::{egui_wgpu, wgpu};
use foveonic::source::Result;

/// Uniform layout shared by the photographic viewport and its shader tests.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ViewParams {
    pub(crate) rotation: [[f32; 4]; 2],
    pub(crate) rect: [f32; 4],
    pub(crate) circle: [f32; 4],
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
        } else if format.is_srgb() {
            Self::SrgbLinear
        } else {
            Self::SrgbEncoded
        }
    }
    pub fn managed(self) -> bool {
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

fn display_context(format: wgpu::TextureFormat) -> serde_json::Value {
    let target = Target::for_format(format);
    serde_json::json!({"surface_format":format!("{format:?}"), "presentation":target.encoding()})
}

fn warns_srgb_fallback(target: Target, macos: bool) -> bool {
    macos && !target.managed()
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

/// The priority gate of the engine sharing the display device, once it exists.
/// Every surface configuration runs through it, so no GPU submission races the
/// configuration's wait for an idle queue. Before the engine starts nothing else
/// submits.
#[derive(Clone, Default)]
pub struct SurfaceGate(
    std::sync::Arc<std::sync::OnceLock<std::sync::Arc<foveonic::priority::Gate>>>,
);

impl SurfaceGate {
    pub fn attach(&self, gate: std::sync::Arc<foveonic::priority::Gate>) {
        let _ = self.0.set(gate);
    }

    fn around(&self) -> egui_wgpu::SurfaceConfigure {
        let gate = self.0.clone();
        std::sync::Arc::new(move |configure: &mut dyn FnMut()| match gate.get() {
            Some(gate) => gate.reconfigure(configure),
            None => configure(),
        })
    }
}

/// Managed macOS windows prefer floating presentation. Unsupported surfaces
/// retain the ordinary sRGB format and its matching display mapping.
pub fn configure(
    mut config: egui_wgpu::WgpuConfiguration,
    surface: &SurfaceGate,
) -> egui_wgpu::WgpuConfiguration {
    config.on_surface_configure = Some(surface.around());
    // The engine learns GPU costs from its own submissions, so it is told
    // of each frame the app submits on the device they share.
    let observe = config.on_paint_stage.take();
    let gate = surface.0.clone();
    config.on_paint_stage = Some(std::sync::Arc::new(
        move |timing: egui_wgpu::PaintTiming| {
            if matches!(timing.stage, egui_wgpu::PaintStage::QueueSubmit) {
                if let Some(gate) = gate.get() {
                    gate.submitted_outside_engine();
                }
            }
            if let Some(observe) = &observe {
                observe(timing);
            }
        },
    ));
    if cfg!(target_os = "macos") {
        config.preferred_framebuffer_format = Some(wgpu::TextureFormat::Rgba16Float);
        // The viewport and egui write encoded sRGB, extended beyond 0..1.
        config.preferred_color_space = wgpu::SurfaceColorSpace::ExtendedSrgb;
    }
    config
}

pub struct Host {
    pub target: Target,
    last_refresh_error: Option<String>,
    #[cfg(target_os = "macos")]
    platform: macos::LayerColor,
}

impl Host {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self> {
        Self::initialize(cc).map_err(|error| {
            foveonic::support::reported_error(
                "display.initialize",
                error,
                foveonic::support::OperationContext::default(),
            )
        })
    }

    fn initialize(cc: &eframe::CreationContext<'_>) -> Result<Self> {
        let format = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("missing display device")?
            .target_format;
        let target = Target::for_format(format);
        let context = display_context(format);
        foveonic::support::update_context("display", context.clone());
        let fallback = warns_srgb_fallback(target, cfg!(target_os = "macos"));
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
        #[cfg(target_os = "macos")]
        let mut platform = macos::LayerColor::new(target.managed())?;
        #[cfg(target_os = "macos")]
        platform.refresh(cc)?;
        Ok(Self {
            target,
            last_refresh_error: None,
            #[cfg(target_os = "macos")]
            platform,
        })
    }

    /// wgpu sets the layer's color space on every surface configuration; check
    /// each frame so a configuration that disagrees is reported. ColorSync
    /// handles monitor changes itself.
    pub fn refresh(&mut self, frame: &eframe::Frame) -> Result<()> {
        #[cfg(target_os = "macos")]
        let result = self.platform.refresh(frame);
        #[cfg(not(target_os = "macos"))]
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

#[cfg(target_os = "macos")]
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
