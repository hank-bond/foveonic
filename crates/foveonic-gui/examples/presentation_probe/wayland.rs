//! Asks the Wayland compositor what color management it offers, which descriptions it prefers for this window and each output, and optionally tags the window.

use serde_json::{json, Value};
use std::os::fd::AsRawFd;
use wayland_client::{
    backend::{Backend, ObjectId},
    delegate_noop,
    protocol::{wl_output, wl_registry, wl_surface::WlSurface},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_output_v1::WpColorManagementOutputV1,
    wp_color_management_surface_feedback_v1::WpColorManagementSurfaceFeedbackV1,
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{self, WpColorManagerV1},
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};

/// Roundtrips allowed for descriptions to become ready, then for their information.
const SETTLE_ROUNDTRIPS: usize = 10;

/// A guest on the window's own Wayland connection, with a private event
/// queue. The window's surface must be on this connection for the compositor
/// to report or accept its description.
pub struct Session {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    surface: WlSurface,
}

#[derive(Default)]
struct State {
    globals: Vec<(u32, String, u32)>,
    manager: Option<WpColorManagerV1>,
    supported: Supported,
    outputs: Vec<(wl_output::WlOutput, Option<String>)>,
    descriptions: Vec<Description>,
}

#[derive(Default, serde::Serialize)]
struct Supported {
    features: Vec<String>,
    intents: Vec<String>,
    transfer_functions: Vec<String>,
    primaries: Vec<String>,
    done: bool,
}

struct Description {
    label: String,
    proxy: WpImageDescriptionV1,
    /// Descriptions the app creates itself refuse `get_information`.
    informative: bool,
    status: Option<Result<String, String>>,
    information: Vec<String>,
    icc: Option<Value>,
    information_requested: bool,
    information_done: bool,
}

impl Session {
    /// # Safety
    /// `display` and `surface` must be the live libwayland pointers of this
    /// process's window, and must outlive the session.
    pub unsafe fn new(
        display: *mut std::ffi::c_void,
        surface: *mut std::ffi::c_void,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // SAFETY: the caller guarantees both pointers stay live.
        let (connection, surface) = unsafe {
            let backend = Backend::from_foreign_display(display.cast());
            let connection = Connection::from_backend(backend);
            let id = ObjectId::from_ptr(WlSurface::interface(), surface.cast())?;
            let surface = WlSurface::from_id(&connection, id)?;
            (connection, surface)
        };
        let mut queue = connection.new_event_queue();
        let handle = queue.handle();
        let registry = connection.display().get_registry(&handle, ());
        let mut state = State::default();
        queue.roundtrip(&mut state)?;
        for (name, interface, version) in state.globals.clone() {
            let manager = WpColorManagerV1::interface();
            let output = wl_output::WlOutput::interface();
            if interface == manager.name {
                state.manager =
                    Some(registry.bind(name, version.min(manager.version), &handle, ()));
            } else if interface == output.name {
                let output = registry.bind(name, version.min(output.version), &handle, ());
                state.outputs.push((output, None));
            }
        }
        queue.roundtrip(&mut state)?;
        Ok(Self {
            connection,
            queue,
            state,
            surface,
        })
    }

    /// Reports the compositor's process, its color-management support and the
    /// image descriptions it prefers for each output and for this window.
    pub fn report(&mut self) -> Value {
        let compositor = compositor(&self.connection);
        let globals: Vec<String> = self
            .state
            .globals
            .iter()
            .map(|(_, interface, version)| format!("{interface} v{version}"))
            .collect();
        let Some(manager) = self.state.manager.clone() else {
            return json!({"compositor": compositor, "color_manager": null, "globals": globals});
        };
        let handle = self.queue.handle();
        for (output, name) in &self.state.outputs {
            let label = format!("output {}", name.as_deref().unwrap_or("?"));
            let proxy = manager
                .get_output(output, &handle, ())
                .get_image_description(&handle, self.state.descriptions.len());
            self.state
                .descriptions
                .push(Description::new(label, proxy, true));
        }
        let feedback = manager.get_surface_feedback(&self.surface, &handle, ());
        let proxy = feedback.get_preferred(&handle, self.state.descriptions.len());
        self.state
            .descriptions
            .push(Description::new("window preferred".into(), proxy, true));
        let error = self.settle().err().map(|e| e.to_string());
        let descriptions: Vec<Value> = self
            .state
            .descriptions
            .iter()
            .map(Description::report)
            .collect();
        json!({
            "compositor": compositor,
            "color_manager": {"version": manager.version(), "supported": self.state.supported},
            "descriptions": descriptions,
            "error": error,
            "globals": globals,
        })
    }

    /// Attaches a description to the window: `scrgb` (the Windows scRGB
    /// description) or `srgb`. A Vulkan driver that already describes this
    /// surface makes the compositor end the connection with `surface_exists`.
    /// Anything the compositor does not advertise would also end it, so those
    /// requests are refused here instead.
    pub fn tag(&mut self, tag: &str) -> Value {
        let Some(manager) = self.state.manager.clone() else {
            return json!({"tag": tag, "error": "no color manager"});
        };
        let supported = &self.state.supported;
        let has = |list: &[String], name: &str| list.iter().any(|n| n == name);
        let missing = match tag {
            "scrgb" => !has(&supported.features, "WindowsScrgb"),
            "srgb" => {
                !has(&supported.features, "Parametric")
                    || !has(&supported.primaries, "Srgb")
                    || !has(&supported.transfer_functions, "Gamma22")
            }
            _ => return json!({"tag": tag, "error": "unknown tag, use scrgb or srgb"}),
        };
        if missing {
            let error = "the compositor does not advertise what this tag needs";
            return json!({"tag": tag, "error": error});
        }
        let handle = self.queue.handle();
        let index = self.state.descriptions.len();
        let proxy = match tag {
            "scrgb" => manager.create_windows_scrgb(&handle, index),
            _ => {
                let creator = manager.create_parametric_creator(&handle, ());
                creator.set_primaries_named(wp_color_manager_v1::Primaries::Srgb);
                creator.set_tf_named(wp_color_manager_v1::TransferFunction::Gamma22);
                creator.create(&handle, index)
            }
        };
        self.state
            .descriptions
            .push(Description::new(format!("tag {tag}"), proxy.clone(), false));
        let surface = manager.get_surface(&self.surface, &handle, ());
        let result = self.settle().and_then(|()| {
            surface.set_image_description(&proxy, wp_color_manager_v1::RenderIntent::Perceptual);
            self.queue.roundtrip(&mut self.state).map(drop)
        });
        json!({
            "tag": tag,
            "description": self.state.descriptions[index].report(),
            "error": result.err().map(|e| e.to_string()),
        })
    }

    /// Waits for every description to resolve, then for the information of
    /// each one that became ready.
    fn settle(&mut self) -> Result<(), wayland_client::DispatchError> {
        let handle = self.queue.handle();
        for _ in 0..SETTLE_ROUNDTRIPS {
            self.queue.roundtrip(&mut self.state)?;
            let mut pending = false;
            for (index, description) in self.state.descriptions.iter_mut().enumerate() {
                match description.status {
                    None => pending = true,
                    Some(Ok(_)) if !description.informative => {}
                    Some(Ok(_)) if !description.information_requested => {
                        description.proxy.get_information(&handle, index);
                        description.information_requested = true;
                        pending = true;
                    }
                    Some(Ok(_)) if !description.information_done => pending = true,
                    _ => {}
                }
            }
            if !pending {
                break;
            }
        }
        Ok(())
    }
}

impl Description {
    fn new(label: String, proxy: WpImageDescriptionV1, informative: bool) -> Self {
        Self {
            label,
            proxy,
            informative,
            status: None,
            information: Vec::new(),
            icc: None,
            information_requested: false,
            information_done: false,
        }
    }

    fn report(&self) -> Value {
        json!({
            "label": self.label,
            "status": match &self.status {
                None => "pending".to_owned(),
                Some(Ok(identity)) => format!("ready {identity}"),
                Some(Err(failure)) => format!("failed: {failure}"),
            },
            "information": self.information,
            "icc": self.icc,
        })
    }
}

/// The process at the other end of the Wayland socket, read from its peer
/// credentials, since the protocol does not name the compositor.
fn compositor(connection: &Connection) -> Value {
    let fd = connection.backend().poll_fd().as_raw_fd();
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `fd` is the open connection socket. The out-parameters match SO_PEERCRED.
    let status = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &raw mut length,
        )
    };
    if status != 0 {
        return Value::Null;
    }
    let read = |name: &str| {
        std::fs::read_to_string(format!("/proc/{}/{name}", credentials.pid))
            .map(|s| s.replace('\0', " ").trim().to_owned())
            .ok()
    };
    json!({"pid": credentials.pid, "name": read("comm"), "command": read("cmdline")})
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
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
            state.globals.push((name, interface, version));
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            if let Some(entry) = state.outputs.iter_mut().find(|(o, _)| o == output) {
                entry.1 = Some(name);
            }
        }
    }
}

impl Dispatch<WpColorManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpColorManagerV1,
        event: wp_color_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_color_manager_v1::Event;
        let supported = &mut state.supported;
        match event {
            Event::SupportedIntent { render_intent } => {
                supported.intents.push(named(render_intent))
            }
            Event::SupportedFeature { feature } => supported.features.push(named(feature)),
            Event::SupportedTfNamed { tf } => supported.transfer_functions.push(named(tf)),
            Event::SupportedPrimariesNamed { primaries } => {
                supported.primaries.push(named(primaries))
            }
            Event::Done => supported.done = true,
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_image_description_v1::Event;
        let status = &mut state.descriptions[*index].status;
        match event {
            Event::Ready { identity } => *status = Some(Ok(identity.to_string())),
            Event::Ready2 {
                identity_hi,
                identity_lo,
            } => {
                *status = Some(Ok(((u64::from(identity_hi) << 32)
                    | u64::from(identity_lo))
                .to_string()))
            }
            Event::Failed { cause, msg } => *status = Some(Err(format!("{} {msg}", named(cause)))),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_image_description_info_v1::Event;
        let description = &mut state.descriptions[*index];
        match event {
            Event::Done => description.information_done = true,
            Event::IccFile { icc, icc_size } => {
                description.icc = Some(read_icc(icc, icc_size));
                description
                    .information
                    .push(format!("icc_file {icc_size} bytes"));
            }
            other => description.information.push(format!("{other:?}")),
        }
    }
}

/// The compositor shares the profile as a read-only file to map. Reading it
/// from offset zero is equivalent.
fn read_icc(fd: std::os::fd::OwnedFd, size: u32) -> Value {
    use std::os::unix::fs::FileExt;
    let mut bytes = vec![0; size as usize];
    match std::fs::File::from(fd).read_exact_at(&mut bytes, 0) {
        Ok(()) => super::profile::summary(&bytes),
        Err(error) => json!({"error": error.to_string()}),
    }
}

fn named<T: std::fmt::Debug>(value: wayland_client::WEnum<T>) -> String {
    match value {
        wayland_client::WEnum::Value(value) => format!("{value:?}"),
        wayland_client::WEnum::Unknown(raw) => format!("unknown {raw}"),
    }
}

delegate_noop!(State: ignore WpColorManagementOutputV1);
delegate_noop!(State: ignore WpColorManagementSurfaceFeedbackV1);
delegate_noop!(State: WpColorManagementSurfaceV1);
delegate_noop!(State: WpImageDescriptionCreatorParamsV1);
