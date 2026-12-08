//! Describes a floating window to the Wayland compositor and asks which image description it prefers for the window, which tells whether it converts the window to a monitor profile.

use super::monitor::{HostAnswer, HostQuery};
use foveonic::platform::sync::Mutex;
use std::{ffi::c_void, ptr::NonNull, sync::Arc};
use wayland_client::{
    backend::{Backend, ObjectId},
    delegate_noop,
    protocol::{wl_registry, wl_surface::WlSurface},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_surface_feedback_v1::WpColorManagementSurfaceFeedbackV1,
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{
        self, Feature, Primaries, RenderIntent, TransferFunction, WpColorManagerV1,
    },
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};

/// The global of the staging protocol color-management-v1.
const COLOR_MANAGER: &str = "wp_color_manager_v1";
/// sRGB's red, green and blue primaries and D65 white, as CIE xy times a
/// million in the order of the protocol's `primaries` event.
const SRGB_PRIMARIES: [i32; 8] = [
    640_000, 330_000, 300_000, 600_000, 150_000, 60_000, 312_700, 329_000,
];
/// Compositors round chromaticities. Display P3's red, the nearest common
/// wider gamut, lies 0.04 from sRGB's.
const SRGB_TOLERANCE: i32 = 5_000;
const PROFILE_UNKNOWN: &str =
    "This desktop doesn't say which color profile your screen uses, so colors are shown as sRGB.";

type Error = Box<dyn std::error::Error>;

/// Whether the compositor can take the floating window's description, asked on
/// a short-lived connection of its own before the window exists, because the
/// answer chooses the surface. A Wayland session without it presents 8-bit
/// sRGB. The connection comes from the environment, as winit's does, so
/// without a compositor to ask, as in an X11 session, the window is not a
/// Wayland one either.
pub fn describes_floating() -> bool {
    let support = || -> Result<Support, Error> {
        let connection = Connection::connect_to_env()?;
        let (mut queue, Some(manager)) = bind_manager(&connection)? else {
            return Ok(Support::default());
        };
        let mut events = Events::default();
        queue.roundtrip(&mut events)?;
        manager.destroy();
        Ok(events.support)
    };
    support().is_ok_and(|support| support.floating())
}

/// A compositor that prefers an ICC profile or primaries other than sRGB for
/// the window converts it to that description, as KWin does to an output's
/// ICC profile. One that prefers sRGB treats the screen as sRGB whatever its
/// profile, as Mutter does, and one without color management says nothing.
/// Each query asks again, so it follows the window to another output.
///
/// A `floating` window is first given its description. Without it the
/// compositor would read the window's linear values as sRGB, so failing to
/// describe it is an error.
///
/// # Safety
/// `display` and `surface` must be the live `wl_display` and `wl_surface` of
/// this process's window, and both must stay alive until the query is
/// dropped.
pub unsafe fn host_query(
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
    floating: bool,
) -> Result<HostQuery, String> {
    // SAFETY: the caller guarantees both pointers.
    let feedback = unsafe { Feedback::new(display, surface, floating) };
    if floating {
        if let Err(error) = &feedback {
            return Err(format!("Wayland: {error}"));
        }
    }
    Ok(match feedback {
        Ok(Some(feedback)) => {
            let feedback = Mutex::new(feedback);
            Arc::new(move |_| match feedback.lock().unwrap().preferred() {
                Ok(preferred) => preferred.answer(),
                Err(error) => HostAnswer::Unknown(format!("Wayland: {error}")),
            })
        }
        Ok(None) => Arc::new(|_| HostAnswer::Unconverted(Err(PROFILE_UNKNOWN.into()))),
        Err(error) => {
            let error = format!("Wayland: {error}");
            Arc::new(move |_| HostAnswer::Unknown(error.clone()))
        }
    })
}

/// Lists the compositor's globals on a private queue of `connection` and binds
/// its color manager, `None` when it offers none. The manager's supported
/// features arrive at the queue's next roundtrip.
fn bind_manager(
    connection: &Connection,
) -> Result<(EventQueue<Events>, Option<WpColorManagerV1>), Error> {
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let registry = connection.display().get_registry(&handle, ());
    let mut events = Events::default();
    queue.roundtrip(&mut events)?;
    // A preferred description that needs a later version than the one bound
    // fails, so bind the latest both sides know.
    let manager = events.color_manager.map(|(name, version)| {
        let version = version.min(WpColorManagerV1::interface().version);
        registry.bind(name, version, &handle, ())
    });
    Ok((queue, manager))
}

/// Waits for the compositor to answer whether the description it is making is
/// ready.
fn ready(queue: &mut EventQueue<Events>, events: &mut Events) -> Result<(), Error> {
    queue.roundtrip(events)?;
    match events.ready.take() {
        Some(ready) => ready.map_err(Into::into),
        None => Err("the description was not ready".into()),
    }
}

/// The window's color feedback, on a private queue of the window's own
/// connection.
struct Feedback {
    queue: EventQueue<Events>,
    feedback: WpColorManagementSurfaceFeedbackV1,
}

impl Feedback {
    /// Describes a `floating` window first. `None` when the compositor offers
    /// no color management, which is an error for a `floating` window.
    unsafe fn new(
        display: NonNull<c_void>,
        surface: NonNull<c_void>,
        floating: bool,
    ) -> Result<Option<Self>, Error> {
        // SAFETY: the caller guarantees both pointers. A foreign display stays
        // open when the connection drops.
        let (connection, surface) = unsafe {
            let connection =
                Connection::from_backend(Backend::from_foreign_display(display.as_ptr().cast()));
            let id = ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast())?;
            let surface = WlSurface::from_id(&connection, id)?;
            (connection, surface)
        };
        let (mut queue, manager) = bind_manager(&connection)?;
        let Some(manager) = manager else {
            return match floating {
                true => Err("the compositor offers no color management".into()),
                false => Ok(None),
            };
        };
        if floating {
            describe(&manager, &surface, &mut queue)?;
        }
        let feedback = manager.get_surface_feedback(&surface, &queue.handle(), ());
        // The feedback and the window's description outlive the manager.
        manager.destroy();
        Ok(Some(Self { queue, feedback }))
    }

    /// The description the compositor prefers for the window now.
    fn preferred(&mut self) -> Result<Preferred, Error> {
        let handle = self.queue.handle();
        let mut events = Events::default();
        let description = self.feedback.get_preferred(&handle, ());
        let ready = ready(&mut self.queue, &mut events);
        if ready.is_ok() {
            description.get_information(&handle, ());
            self.queue.roundtrip(&mut events)?;
        }
        description.destroy();
        ready.map(|()| events.preferred)
    }
}

/// Describes the floating window as linear sRGB, extended beyond 0..1, at the
/// default luminances. Those put reference white at 80 nits, the value 1, so
/// the final pass writes SDR white at 1 and the compositor shows it at its own
/// SDR white. Windows-scRGB, which puts white at 2.5375, is a feature Mutter
/// does not offer. The perceptual intent is the one every compositor offers.
/// The window's color-management surface lives until it is destroyed, which
/// the app never does, so the window keeps the description for its lifetime.
/// With a pass-through swapchain the Vulkan driver creates no such surface,
/// so this is the window's only one.
fn describe(
    manager: &WpColorManagerV1,
    surface: &WlSurface,
    queue: &mut EventQueue<Events>,
) -> Result<(), Error> {
    let handle = queue.handle();
    let creator = manager.create_parametric_creator(&handle, ());
    creator.set_primaries_named(Primaries::Srgb);
    creator.set_tf_named(TransferFunction::ExtLinear);
    let description = creator.create(&handle, ());
    let ready = ready(queue, &mut Events::default());
    if ready.is_ok() {
        let window = manager.get_surface(surface, &handle, ());
        window.set_image_description(&description, RenderIntent::Perceptual);
    }
    description.destroy();
    ready.map_err(|error| format!("the window's description failed: {error}"))?;
    // The description applies at the window's next commit, which the
    // driver's next present makes.
    queue.flush()?;
    Ok(())
}

/// What the compositor offers for the floating window's description.
#[derive(Debug, Default)]
struct Support {
    parametric: bool,
    srgb_primaries: bool,
    ext_linear: bool,
}

impl Support {
    fn floating(&self) -> bool {
        self.parametric && self.srgb_primaries && self.ext_linear
    }
}

/// What the compositor said about the window's preferred description.
#[derive(Debug, Default)]
struct Preferred {
    icc: bool,
    primaries: Option<[i32; 8]>,
}

impl Preferred {
    fn answer(&self) -> HostAnswer {
        let srgb = |primaries: &[i32; 8]| {
            primaries
                .iter()
                .zip(SRGB_PRIMARIES)
                .all(|(value, srgb)| (value - srgb).abs() <= SRGB_TOLERANCE)
        };
        match (self.icc, &self.primaries) {
            (true, _) => HostAnswer::Converts { sdr_white: 1. },
            (false, Some(primaries)) if !srgb(primaries) => HostAnswer::Converts { sdr_white: 1. },
            (false, Some(_)) => HostAnswer::Unconverted(Err(PROFILE_UNKNOWN.into())),
            (false, None) => {
                HostAnswer::Unknown("Wayland: the preferred description has no primaries".into())
            }
        }
    }
}

#[derive(Default)]
struct Events {
    /// The global's name and version.
    color_manager: Option<(u32, u32)>,
    support: Support,
    ready: Option<Result<(), String>>,
    preferred: Preferred,
}

delegate_noop!(Events: ignore WpColorManagementSurfaceFeedbackV1);
delegate_noop!(Events: WpImageDescriptionCreatorParamsV1);
delegate_noop!(Events: WpColorManagementSurfaceV1);

impl Dispatch<WpColorManagerV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &WpColorManagerV1,
        event: wp_color_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wayland_client::WEnum::Value;
        let support = &mut events.support;
        match event {
            wp_color_manager_v1::Event::SupportedFeature {
                feature: Value(Feature::Parametric),
            } => support.parametric = true,
            wp_color_manager_v1::Event::SupportedPrimariesNamed {
                primaries: Value(Primaries::Srgb),
            } => support.srgb_primaries = true,
            wp_color_manager_v1::Event::SupportedTfNamed {
                tf: Value(TransferFunction::ExtLinear),
            } => support.ext_linear = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Events {
    fn event(
        events: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == COLOR_MANAGER {
                events.color_manager = Some((name, version));
            }
        }
    }
}

impl Dispatch<WpImageDescriptionV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_v1::Event::Ready { .. }
            | wp_image_description_v1::Event::Ready2 { .. } => events.ready = Some(Ok(())),
            wp_image_description_v1::Event::Failed { msg, .. } => events.ready = Some(Err(msg)),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Events {
    fn event(
        events: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_info_v1::Event::IccFile { .. } => events.preferred.icc = true,
            wp_image_description_info_v1::Event::Primaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => events.preferred.primaries = Some([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(icc: bool, primaries: Option<[i32; 8]>) -> HostAnswer {
        Preferred { icc, primaries }.answer()
    }

    #[test]
    fn an_icc_or_wider_description_converts() {
        assert!(matches!(answer(true, None), HostAnswer::Converts { .. }));
        // Adobe RGB, as KWin reports for an output with the smoke's profile.
        let adobe = [
            640_000, 330_000, 210_000, 710_000, 150_000, 60_000, 312_700, 329_000,
        ];
        assert!(matches!(
            answer(false, Some(adobe)),
            HostAnswer::Converts { .. }
        ));
    }

    #[test]
    fn an_srgb_description_converts_nothing_and_names_no_profile() {
        let rounded = SRGB_PRIMARIES.map(|value| value + 900);
        for primaries in [SRGB_PRIMARIES, rounded] {
            assert!(matches!(
                answer(false, Some(primaries)),
                HostAnswer::Unconverted(Err(_))
            ));
        }
    }

    #[test]
    fn a_floating_window_needs_a_parametric_extended_linear_srgb_description() {
        let offered = |parametric, srgb_primaries, ext_linear| {
            Support {
                parametric,
                srgb_primaries,
                ext_linear,
            }
            .floating()
        };
        // KWin 6.3.2 and later, Mutter 48 and later, and Hyprland offer all three.
        assert!(offered(true, true, true));
        // A compositor with only Windows-scRGB, or without the linear
        // transfer function, keeps the 8-bit surface.
        assert!(!offered(false, true, true));
        assert!(!offered(true, true, false));
        assert!(!offered(true, false, true));
    }

    #[test]
    fn a_description_without_primaries_is_unknown() {
        assert!(matches!(answer(false, None), HostAnswer::Unknown(_)));
    }
}
