//! Asks the Wayland compositor whether it offers color management, which means it converts windows to the output's profile.

use super::monitor::{HostAnswer, HostQuery};
use std::{ffi::c_void, ptr::NonNull, sync::Arc};
use wayland_client::{backend::Backend, protocol::wl_registry, Connection, Dispatch, QueueHandle};

/// The global of the staging protocol color-management-v1. Compositors that
/// offer it, KWin from Plasma 6.3 and Mutter from GNOME 48, convert every
/// window to the output's profile, whether the window describes its colors or
/// not. The app only looks for the global and never binds it.
const COLOR_MANAGER: &str = "wp_color_manager_v1";
/// Without color management a Wayland compositor names no monitor profile.
const PROFILE_UNKNOWN: &str =
    "This desktop doesn't say which color profile your screen uses, so colors are shown as sRGB.";

/// Lists the compositor's globals once, since a compositor offers color
/// management for the whole session.
///
/// # Safety
/// `display` must be the live `wl_display` of this process's window.
pub unsafe fn host_query(display: NonNull<c_void>) -> HostQuery {
    // SAFETY: the caller guarantees a live display.
    let globals = unsafe { globals(display) }.map_err(|error| format!("Wayland: {error}"));
    Arc::new(move |_| match &globals {
        Ok(globals) => answer(globals),
        Err(error) => HostAnswer::Unknown(error.clone()),
    })
}

fn answer(globals: &[String]) -> HostAnswer {
    if globals.iter().any(|global| global == COLOR_MANAGER) {
        HostAnswer::Converts { sdr_white: 1. }
    } else {
        HostAnswer::Unconverted(Err(PROFILE_UNKNOWN.into()))
    }
}

/// One registry roundtrip on a private queue of the window's own connection.
unsafe fn globals(display: NonNull<c_void>) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    // SAFETY: the caller guarantees a live display. A foreign display stays
    // open when the connection drops.
    let connection =
        Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) });
    let mut queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut globals = Globals::default();
    queue.roundtrip(&mut globals)?;
    Ok(globals.0)
}

#[derive(Default)]
struct Globals(Vec<String>);

impl Dispatch<wl_registry::WlRegistry, ()> for Globals {
    fn event(
        globals: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { interface, .. } = event {
            globals.0.push(interface);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer_for(globals: &[&str]) -> HostAnswer {
        answer(
            &globals
                .iter()
                .map(|global| global.to_string())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_compositor_offering_color_management_converts() {
        assert!(matches!(
            answer_for(&["wl_compositor", COLOR_MANAGER, "wl_output"]),
            HostAnswer::Converts { .. }
        ));
    }

    #[test]
    fn a_compositor_without_it_converts_nothing_and_names_no_profile() {
        assert!(matches!(
            answer_for(&["wl_compositor", "wl_output"]),
            HostAnswer::Unconverted(Err(_))
        ));
    }
}
