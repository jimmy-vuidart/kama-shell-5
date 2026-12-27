//! Taking the hardware: the GPU of the seat, its renderer, the connectors
//! and the CRTC each screen gets, `--probe`, and lighting a screen.

use super::*;

/// Prepares rendering and mode setting on an opened GPU. The screens are left
/// as the login screen left them, until each one is lit.
pub(super) fn prepare(fd: OwnedFd) -> anyhow::Result<(Gpu, DrmDeviceNotifier)> {
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let node = DrmNode::from_file(&fd).context("cannot identify the GPU")?;
    // Turning every screen off first (`true`) was seen to wait 3 s per screen
    // on NVIDIA after a login from GDM, the screens black meanwhile (see
    // decisions-techniques.md). Each screen keeps the CRTC the login screen gave it (the scanner
    // restores it), so lighting it is the first change.
    let (drm, drm_events) =
        crate::startup::timed("DRM device set up", || DrmDevice::new(fd.clone(), false))
            .context("cannot set up DRM")?;
    let gbm = GbmDevice::new(fd).context("cannot set up GBM")?;

    let mut renderer = crate::startup::timed("EGL renderer created", || create_renderer(&gbm))?;
    let shaders = crate::startup::timed("shaders compiled", || Shaders::compile(&mut renderer))
        .context("cannot compile the shaders")?;

    let render_node = EGLDevice::device_for_display(renderer.egl_context().display())
        .ok()
        .and_then(|device| device.try_get_render_node().ok().flatten())
        .unwrap_or(node);
    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(render_node).into());
    let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let manager = DrmOutputManager::new(
        drm,
        allocator,
        exporter,
        Some(gbm),
        COLOR_FORMATS,
        render_formats,
    );
    let gpu = Gpu {
        renderer,
        shaders,
        manager,
    };
    Ok((gpu, drm_events))
}

/// The role and place of each screen found; `None` for a screen left off.
/// Roles go by the shape of the screens, places by their logical size.
pub(super) fn plan(
    found: &[Found],
    roles: &RoleConfig,
    scales: &ScaleConfig,
) -> Vec<Option<ScreenInfo>> {
    let connected: Vec<Connected> = found
        .iter()
        .map(|screen| {
            let (w, h) = screen.mode.size();
            Connected {
                name: screen.name.clone(),
                size: ModelSize::new(i32::from(w), i32::from(h)),
            }
        })
        .collect();
    let roles = assign_roles(&connected, roles);
    let placed: Vec<_> = connected
        .iter()
        .zip(&roles)
        .filter_map(|(screen, role)| {
            let role = (*role)?;
            Some((role, scales.of(role).logical(screen.size)))
        })
        .collect();
    let mut places = origins(&placed).into_iter().zip(&placed);

    let screens = found.iter().zip(roles).enumerate();
    screens
        .map(|(index, (_, role))| {
            let role = role?;
            let (corner, (_, size)) = places.next()?;
            Some(ScreenInfo {
                id: OutputId(index as u32 + 1),
                role,
                rect: Rect::new(corner.x, corner.y, size.w, size.h),
                scale: scales.of(role),
            })
        })
        .collect()
}

/// Debug aid: examines the GPU and the screens without showing anything,
/// which works from inside another session. Everything short of taking the
/// seat and setting modes is exercised.
pub fn probe(roles: &RoleConfig, scales: &ScaleConfig) -> anyhow::Result<()> {
    let path = gpu_path("seat0")?;
    info!(gpu = %path.display(), "probing this GPU");
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let fd = rustix::fs::open(&path, flags, rustix::fs::Mode::empty())
        .with_context(|| format!("cannot open {}", path.display()))?;
    let (mut gpu, _events) = prepare(fd)?;
    // Marked inactive, the device leaves the screens alone when it is closed.
    gpu.manager.pause();

    let mut scanner = DrmScanner::new();
    let found = scan(&mut scanner, &gpu.manager)?;
    for (screen, info) in found.iter().zip(plan(&found, roles, scales)) {
        let mode = OutputMode::from(screen.mode);
        info!(
            name = screen.name,
            width = mode.size.w,
            height = mode.size.h,
            refresh_mhz = mode.refresh,
            role = ?info.map(|info| info.role),
            position = ?info.map(|info| (info.rect.x, info.rect.y)),
            scale = ?info.map(|info| info.scale.get()),
            vrr_capable = ?flag(
                gpu.manager.device(),
                screen.connector.handle(),
                "vrr_capable"
            ),
            vrr_switch = flag(gpu.manager.device(), screen.crtc, "VRR_ENABLED").is_some(),
            "screen found"
        );
    }
    let sync = supports_syncobj_eventfd(gpu.manager.device().device_fd());
    info!(
        screens = found.len(),
        explicit_sync = sync,
        "probe done: nothing was displayed"
    );
    Ok(())
}

/// Takes the seat, opens the GPU and lights every screen that gets a role.
pub fn init(
    handle: &LoopHandle<'static, State>,
    roles: &RoleConfig,
    scales: &ScaleConfig,
    game: &GameConfig,
    mouse: &MouseConfig,
    touchpad: &TouchpadConfig,
) -> anyhow::Result<(Udev, Vec<(ScreenInfo, Output)>)> {
    let (mut session, session_events) =
        LibSeatSession::new().map_err(|error| anyhow!("cannot take the seat: {error}"))?;
    let seat = session.seat();
    info!(seat, active = session.is_active(), "seat taken");

    let path = gpu_path(&seat)?;
    info!(gpu = %path.display(), "using this GPU");
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = session
        .open(&path, flags)
        .map_err(|error| anyhow!("cannot open {}: {error}", path.display()))?;
    let (gpu, drm_events) = prepare(fd)?;
    let Gpu {
        mut renderer,
        shaders,
        mut manager,
    } = gpu;

    let udev_backend = UdevBackend::new(&seat)
        .map_err(|error| anyhow!("cannot monitor DRM devices on seat {seat}: {error}"))?;
    let mut scanner = DrmScanner::new();
    let found = scan(&mut scanner, &manager)?;
    let mut screens = Vec::new();
    let mut outputs = Vec::new();
    for (found, info) in found.iter().zip(plan(&found, roles, scales)) {
        let Some(info) = info else {
            warn!(name = found.name, "this screen has no role and stays off");
            continue;
        };
        let step = format!("screen {} lit", found.name);
        let lit = crate::startup::timed(&step, || {
            light(&mut manager, &mut renderer, found, &info, game)
        });
        match lit {
            Ok((screen, output)) => {
                screens.push(screen);
                outputs.push((info, output));
            }
            Err(error) => error!(name = found.name, "cannot light this screen: {error:#}"),
        }
    }
    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| anyhow!("cannot attach input devices to seat {seat}"))?;

    handle
        .insert_source(
            LibinputInputBackend::new(libinput.clone()),
            |event, _, state| {
                if let smithay::backend::input::InputEvent::DeviceAdded { ref device } = event {
                    let led_state = state
                        .seat
                        .get_keyboard()
                        .map(|keyboard| keyboard.led_state());
                    if let Backend::Udev(udev) = &mut state.backend {
                        udev.device_added(device, led_state);
                    }
                    // The settings screen shows the touchpad's settings
                    // only when there is one.
                    state.shell_changed();
                } else if let smithay::backend::input::InputEvent::DeviceRemoved { ref device } =
                    event
                {
                    if let Backend::Udev(udev) = &mut state.backend {
                        udev.device_removed(device);
                    }
                    state.shell_changed();
                }
                state.process_input_event(event);
            },
        )
        .map_err(|error| anyhow!("cannot watch input devices: {error}"))?;
    handle
        .insert_source(session_events, |event, _, state| state.session_event(event))
        .map_err(|error| anyhow!("cannot watch the session: {error}"))?;
    handle
        .insert_source(drm_events, |event, _, state| match event {
            DrmEvent::VBlank(crtc) => state.frame_shown(crtc),
            DrmEvent::Error(error) => error!(%error, "DRM error"),
        })
        .map_err(|error| anyhow!("cannot watch the screens: {error}"))?;
    handle
        .insert_source(udev_backend, |event, _, state| state.udev_event(event))
        .map_err(|error| anyhow!("cannot watch DRM devices: {error}"))?;
    handle.insert_idle(State::sync_connectors);

    let udev = Udev {
        session,
        libinput,
        renderer,
        shaders,
        manager,
        scanner,
        screens,
        connector_timer: None,
        next_output_id: found.len() as u32 + 1,
        roles: roles.clone(),
        scales: *scales,
        active: true,
        outputs_powered: true,
        syncobj: None,
        game: game.clone(),
        mouse: mouse.clone(),
        touchpad: touchpad.clone(),
        pointer_devices: Vec::new(),
        keyboard_devices: Vec::new(),
    };
    Ok((udev, outputs))
}

/// The GPU the firmware booted on, else the first one of the seat.
pub(super) fn gpu_path(seat: &str) -> anyhow::Result<PathBuf> {
    let primary = primary_gpu(seat).context("cannot list GPUs")?;
    match primary {
        Some(path) => Ok(path),
        None => all_gpus(seat)
            .context("cannot list GPUs")?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("no GPU on seat {seat}")),
    }
}

/// Creates the GLES renderer of a GPU.
#[expect(unsafe_code, reason = "Smithay only offers unsafe constructors here")]
pub(super) fn create_renderer(gbm: &GbmDevice<DrmDeviceFd>) -> anyhow::Result<GlesRenderer> {
    // SAFETY: the display must not be terminated behind Smithay's back by
    // other EGL code using the same native display; nothing else in this
    // process creates an EGL display.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.context("cannot set up EGL")?;
    let context = EGLContext::new_with_priority(&display, ContextPriority::High)
        .context("cannot create the EGL context")?;
    // SAFETY: the context must not be current on another thread; it was just
    // created on this one and is handed over to the renderer.
    unsafe { GlesRenderer::new(context) }.context("cannot create the renderer")
}

/// The value of an on/off property of a connector or a CRTC, `None` when the
/// driver does not have it. Game mode reads what the screen and the driver
/// say about a variable refresh rate this way.
pub(super) fn flag<H>(device: &DrmDevice, object: H, name: &str) -> Option<bool>
where
    H: smithay::reexports::drm::control::ResourceHandle,
{
    let properties = device.get_properties(object).ok()?;
    let (handles, values) = properties.as_props_and_values();
    handles.iter().zip(values).find_map(|(handle, value)| {
        let property = device.get_property(*handle).ok()?;
        (property.name().to_str() == Ok(name)).then_some(*value != 0)
    })
}

pub(super) fn connector_name(connector: &connector::Info) -> String {
    format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    )
}

/// Every plugged screen that has a CRTC to drive it, with the mode to use.
pub(super) fn scan(
    scanner: &mut DrmScanner,
    manager: &OutputManager,
) -> anyhow::Result<Vec<Found>> {
    let device = manager.device();
    scanner
        .scan_connectors(device)
        .context("cannot scan connectors")?;

    let mut found = Vec::new();
    for (connector, crtc) in scanner.crtcs() {
        if connector.state() != connector::State::Connected {
            continue;
        }
        let name = connector_name(connector);
        let modes: Vec<ModeInfo> = connector
            .modes()
            .iter()
            .map(|mode| {
                let (w, h) = mode.size();
                ModeInfo {
                    size: ModelSize::new(i32::from(w), i32::from(h)),
                    refresh: OutputMode::from(*mode).refresh,
                    preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                }
            })
            .collect();
        let Some(mode) = pick_mode(&modes).map(|index| connector.modes()[index]) else {
            debug!(name, "this screen offers no mode yet");
            continue;
        };
        found.push(Found {
            connector: connector.clone(),
            crtc,
            name,
            mode,
        });
    }
    // Scan order is not stable across boots; names are.
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Lists the DRM planes usable on a CRTC, excluding NVIDIA overlay planes.
pub(super) fn screen_planes(device: &DrmDevice, crtc: crtc::Handle) -> anyhow::Result<Planes> {
    let mut planes = device.planes(&crtc).context("cannot list planes")?;
    let driver = device.get_driver().context("cannot identify the driver")?;
    let is_nvidia = [driver.name(), driver.description()]
        .iter()
        .any(|text| text.to_string_lossy().to_lowercase().contains("nvidia"));
    if is_nvidia {
        // Its overlay planes are too restricted to be worth trying.
        planes.overlay = Vec::new();
    }
    Ok(planes)
}

/// Initializes (or re-initializes) the `DrmOutput` for a connector/CRTC/mode,
/// probing VRR support and building dmabuf scanout feedback.
pub(super) fn init_surface(
    manager: &mut OutputManager,
    renderer: &mut GlesRenderer,
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: smithay::reexports::drm::control::Mode,
    output: &Output,
) -> anyhow::Result<(ScreenSurface, Option<VrrSupport>, Option<ScanoutFeedback>)> {
    let planes = screen_planes(manager.device(), crtc)?;
    let surface = manager
        .lock()
        .initialize_output::<GlesRenderer, SceneElement>(
            crtc,
            mode,
            &[connector],
            output,
            Some(planes),
            renderer,
            &DrmOutputRenderElements::default(),
        )
        .map_err(|error| anyhow!("{error}"))?;

    // Game mode: what this screen and the driver say about a variable
    // refresh rate. It is only used where it needs no mode set, which would
    // blank the screen each time a game starts or stops.
    let vrr = surface
        .with_compositor(|compositor| compositor.vrr_supported(connector))
        .ok();
    let feedback = match ScanoutFeedback::new(renderer, manager.device(), &surface) {
        Ok(feedback) => Some(feedback),
        Err(error) => {
            warn!(
                name = output.name(),
                "no scanout feedback for games: {error:#}"
            );
            None
        }
    };
    Ok((surface, vrr, feedback))
}

/// Sets a screen's mode and prepares its frame cycle.
pub(super) fn light(
    manager: &mut OutputManager,
    renderer: &mut GlesRenderer,
    found: &Found,
    info: &ScreenInfo,
    game: &GameConfig,
) -> anyhow::Result<(Screen, Output)> {
    let device = manager.device();
    let connector = &found.connector;
    let edid = super::edid::for_connector(device, connector.handle());
    let describe = |text: Option<String>| text.unwrap_or_else(|| "Unknown".into());
    let (width_mm, height_mm) = connector.size().unwrap_or((0, 0));
    let output = Output::new(
        found.name.clone(),
        PhysicalProperties {
            size: (width_mm as i32, height_mm as i32).into(),
            subpixel: connector.subpixel().into(),
            make: describe(edid.as_ref().and_then(|edid| edid.make.clone())),
            model: describe(edid.as_ref().and_then(|edid| edid.model.clone())),
            serial_number: describe(edid.as_ref().and_then(|edid| edid.serial.clone())),
        },
    );
    let mode = OutputMode::from(found.mode);
    let position = (info.rect.x, info.rect.y).into();
    output.set_preferred(mode);
    let scale = OutputScale::Fractional(info.scale.get());
    output.change_current_state(Some(mode), None, Some(scale), Some(position));

    let (surface, vrr, feedback) = init_surface(
        manager,
        renderer,
        connector.handle(),
        found.crtc,
        found.mode,
        &output,
    )?;
    let vrr_usable = matches!(vrr, Some(VrrSupport::Supported));
    info!(
        name = found.name,
        role = ?info.role,
        width = mode.size.w,
        height = mode.size.h,
        refresh_mhz = mode.refresh,
        scale = info.scale.get(),
        vrr = ?vrr,
        vrr_for_games = game.vrr() && vrr_usable,
        direct_scanout_for_games = game.direct_scanout(),
        "screen lit"
    );
    let screen = Screen {
        feedback,
        fed: None,
        cursor_plane: true,
        id: info.id,
        name: found.name.clone(),
        connector: connector.handle(),
        crtc: found.crtc,
        mode: found.mode,
        connection: Connection::Connected,
        surface: Some(surface),
        pacer: FramePacer::default(),
        frame_timer: None,
        callback_timer: None,
        frame: Duration::from_secs_f64(1000.0 / f64::from(mode.refresh.max(1))),
        shown: false,
        boost: Boost::new(game.direct_scanout(), game.vrr() && vrr_usable),
        scanout_stats: ScanoutStats::default(),
        vrr_on: false,
        vrr_usable,
    };
    Ok((screen, output))
}
