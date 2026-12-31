#![expect(clippy::missing_errors_doc)]
#![expect(clippy::undocumented_unsafe_blocks)]
#![expect(clippy::unwrap_used)] // TODO(emilk): avoid unwraps
#![expect(unsafe_code)]

use crate::{
    RenderState, RootStartupFrameTag, StartupGpuStage, SurfaceConfig, SurfaceErrorAction,
    WgpuConfiguration, renderer,
};
use crate::{RendererOptions, capture::CaptureState};
use core::num::NonZeroU32;
use egui::{Context, ViewportId, ViewportIdMap, ViewportIdSet};
use mimageviewer_safe_log::{SafeText, safe_format};
use std::sync::Arc;

struct SurfaceState {
    surface: wgpu::Surface<'static>,
    #[cfg(windows)]
    hwnd: isize,
    transparent: bool,
    alpha_mode: wgpu::CompositeAlphaMode,
    width: u32,
    height: u32,
    resizing: bool,

    /// See [`Painter::set_present_with_transaction`].
    present_with_transaction: bool,

    needs_reconfigure: bool,
    needs_recreate: bool,
}

impl SurfaceState {
    /// Makes a Metal surface present in the current Core Animation transaction, or not.
    ///
    /// Does nothing for other surfaces.
    fn update_present_with_transaction(&self) {
        cfg_select! {
            all(target_os = "macos", feature = "macos-window-resize-jitter-fix") => {
                // Resizing is a bit tricky on macOS.
                // It requires enabling ["present_with_transaction"](https://developer.apple.com/documentation/quartzcore/cametallayer/presentswithtransaction)
                // flag to avoid jittering during the resize. Even though resize jittering on macOS
                // is common across rendering backends, the solution for wgpu/metal is known.
                //
                // See https://github.com/emilk/egui/issues/903
                // SAFETY: `as_hal::<Metal>()` returns `None` unless this surface is backed by
                // wgpu's Metal backend.
                if let Some(hal_surface) = unsafe { self.surface.as_hal::<wgpu::hal::api::Metal>() }
                {
                    hal_surface
                        .render_layer()
                        .lock()
                        .setPresentsWithTransaction(self.resizing || self.present_with_transaction);
                }
            }
            _ => {
                _ = self;
            }
        }
    }
}

/// Everything you need to paint egui with [`wgpu`] on [`winit`].
///
/// Alternatively you can use [`crate::Renderer`] directly.
///
/// NOTE: all egui viewports share the same painter.
pub struct Painter {
    startup_present: crate::startup_diagnostics::RootPresentObserver,
    context: Context,
    config: WgpuConfiguration,
    options: RendererOptions,
    support_transparent_backbuffer: bool,
    screen_capture_state: Option<CaptureState>,

    instance: wgpu::Instance,
    render_state: Option<RenderState>,

    // Per viewport/window:
    depth_texture_view: ViewportIdMap<wgpu::TextureView>,
    msaa_texture_view: ViewportIdMap<wgpu::TextureView>,
    display_color_passes: ViewportIdMap<crate::DisplayColorPass>,
    surfaces: ViewportIdMap<SurfaceState>,
}

/// Only the first root installation may return UnsupportedSurface to run_native.
/// Presentation observers remain pending beyond installation, so they do not
/// decide this policy. Every resize, recreation and child install stays fatal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceConfigurationFailure {
    InitialRoot,
    Runtime,
}

impl SurfaceConfigurationFailure {
    fn for_install(viewport: ViewportId, creating_render_state: bool) -> Self {
        if viewport == ViewportId::ROOT && creating_render_state {
            Self::InitialRoot
        } else {
            Self::Runtime
        }
    }
}

fn require_surface_configuration<T>(
    value: Option<T>,
    adapter: &wgpu::AdapterInfo,
    config: &WgpuConfiguration,
    observe: bool,
    failure: SurfaceConfigurationFailure,
) -> Result<T, crate::WgpuError> {
    if observe {
        config.startup_end(StartupGpuStage::SurfaceCapabilities, value.is_some());
    }
    if failure == SurfaceConfigurationFailure::Runtime {
        return Ok(value.expect("The surface isn't supported by this adapter"));
    }
    value.ok_or_else(|| crate::WgpuError::UnsupportedSurface {
        adapter: adapter.name.clone(),
        backend: adapter.backend,
    })
}

#[cfg(test)]
mod surface_configuration_tests {
    use super::*;
    use crate::StartupDiagnosticEvent;
    use std::sync::Mutex;

    #[test]
    fn unsupported_surface_is_an_error_with_gpu_and_failed_capabilities_stage() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = events.clone();
        let config = WgpuConfiguration {
            startup_diagnostics: Some(Arc::new(move |event| observed.lock().unwrap().push(event))),
            ..Default::default()
        };
        let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12);
        info.name = "injected GPU".into();
        config.startup_begin(StartupGpuStage::SurfaceCapabilities);
        let error = require_surface_configuration::<()>(
            None,
            &info,
            &config,
            true,
            SurfaceConfigurationFailure::InitialRoot,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            crate::WgpuError::UnsupportedSurface {
                backend: wgpu::Backend::Dx12,
                ..
            }
        ));
        assert!(error.to_string().contains("injected GPU"));
        let events = events.lock().unwrap();
        assert!(matches!(
            events.as_slice(),
            [
                StartupDiagnosticEvent::Begin(StartupGpuStage::SurfaceCapabilities),
                StartupDiagnosticEvent::End {
                    stage: StartupGpuStage::SurfaceCapabilities,
                    success: false
                }
            ]
        ));
    }

    #[test]
    fn supported_surface_preserves_configuration_and_runtime_has_no_startup_events() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = events.clone();
        let config = WgpuConfiguration {
            startup_diagnostics: Some(Arc::new(move |event| observed.lock().unwrap().push(event))),
            ..Default::default()
        };
        let info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12);
        assert_eq!(
            require_surface_configuration(
                Some(42),
                &info,
                &config,
                true,
                SurfaceConfigurationFailure::InitialRoot
            )
            .unwrap(),
            42
        );
        assert!(matches!(
            events.lock().unwrap().as_slice(),
            [StartupDiagnosticEvent::End {
                stage: StartupGpuStage::SurfaceCapabilities,
                success: true
            }]
        ));
        events.lock().unwrap().clear();
        assert_eq!(
            require_surface_configuration(
                Some(7),
                &info,
                &config,
                false,
                SurfaceConfigurationFailure::Runtime
            )
            .unwrap(),
            7
        );
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn only_fresh_root_installation_returns_surface_error() {
        let child = ViewportId(egui::Id::unique("surface-child"));
        for (viewport, fresh) in [
            (ViewportId::ROOT, true),
            (ViewportId::ROOT, false),
            (child, true),
            (child, false),
        ] {
            let failure = SurfaceConfigurationFailure::for_install(viewport, fresh);
            assert_eq!(
                failure == SurfaceConfigurationFailure::InitialRoot,
                viewport == ViewportId::ROOT && fresh
            );
            let config = WgpuConfiguration::default();
            let info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // In particular, a recreated root may still have pending startup
                // observations. That must not turn its runtime failure into Err.
                require_surface_configuration::<()>(
                    None,
                    &info,
                    &config,
                    viewport == ViewportId::ROOT,
                    failure,
                )
            }));
            if failure == SurfaceConfigurationFailure::InitialRoot {
                assert!(matches!(
                    result,
                    Ok(Err(crate::WgpuError::UnsupportedSurface { .. }))
                ));
            } else {
                let panic =
                    result.expect_err("runtime must panic rather than return Err and continue");
                let message = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap();
                assert!(message.contains("The surface isn't supported by this adapter"));
            }
        }
    }
}

impl Painter {
    /// Manages [`wgpu`] state, including surface state, required to render egui.
    ///
    /// Only the [`wgpu::Instance`] is initialized here. Device selection and the initialization
    /// of render + surface state is deferred until the painter is given its first window target
    /// via [`set_window()`](Self::set_window). (Ensuring that a device that's compatible with the
    /// native window is chosen)
    ///
    /// Before calling [`paint_and_update_textures()`](Self::paint_and_update_textures) a
    /// [`wgpu::Surface`] must be initialized (and corresponding render state) by calling
    /// [`set_window()`](Self::set_window) once you have
    /// a [`winit::window::Window`] with a valid `.raw_window_handle()`
    /// associated.
    pub async fn new(
        context: Context,
        config: WgpuConfiguration,
        support_transparent_backbuffer: bool,
        options: RendererOptions,
    ) -> Self {
        config.startup_begin(StartupGpuStage::Instance);
        let instance = config.wgpu_setup.new_instance().await;
        config.startup_end(StartupGpuStage::Instance, true);

        Self {
            startup_present: Default::default(),
            context,
            config,
            options,
            support_transparent_backbuffer,
            screen_capture_state: None,

            instance,
            render_state: None,

            depth_texture_view: Default::default(),
            surfaces: Default::default(),
            msaa_texture_view: Default::default(),
            display_color_passes: Default::default(),
        }
    }

    /// Get the [`RenderState`].
    ///
    /// Will return [`None`] if the render state has not been initialized yet.
    pub fn render_state(&self) -> Option<RenderState> {
        self.render_state.clone()
    }

    /// The surface configuration (present mode, frame latency) the surfaces are configured with.
    pub fn surface_config(&self) -> SurfaceConfig {
        self.config.surface
    }

    /// Change the surface configuration (present mode, frame latency) at runtime.
    ///
    /// All surfaces are reconfigured before the next paint.
    ///
    /// This is cheap to call every frame.
    pub fn set_surface_config(&mut self, surface_config: SurfaceConfig) {
        if self.config.surface == surface_config {
            return;
        }

        self.config.surface = surface_config;

        #[expect(clippy::iter_over_hash_type)]
        for surface in self.surfaces.values_mut() {
            surface.needs_reconfigure = true;
        }
    }

    /// Makes the surface of `viewport_id` keep its alpha, or makes it opaque again.
    ///
    /// A surface that keeps its alpha shows what is behind it where egui paints nothing or
    /// clears it. That is the window's background, or a view below egui's surface,
    /// e.g. an [`egui::EmbeddedView`] with [`egui::EmbeddedViewPlacement::Below`].
    ///
    /// Each surface starts out with the `support_transparent_backbuffer` passed to [`Self::new`].
    /// Call this after [`Self::set_window`] for the viewport, since it does nothing for a
    /// viewport that has no surface yet.
    ///
    /// The surface is reconfigured before the next paint.
    ///
    /// This is cheap to call every frame.
    pub fn set_transparent(&mut self, viewport_id: ViewportId, transparent: bool) {
        let Some(render_state) = &self.render_state else {
            return;
        };
        let Some(surface) = self.surfaces.get_mut(&viewport_id) else {
            return;
        };
        if surface.transparent == transparent {
            return;
        }

        surface.transparent = transparent;
        surface.alpha_mode = Self::alpha_mode(&surface.surface, render_state, transparent);
        surface.needs_reconfigure = true;
    }

    /// Presents the frames of `viewport_id` together with the changes to the native views of
    /// its window, or stops doing so.
    ///
    /// Use this when a native view must move in step with what egui paints, e.g. an
    /// [`egui::EmbeddedView`]. Otherwise the frame can appear after the view has moved.
    ///
    /// On macOS with Metal, this sets
    /// [`presentsWithTransaction`](https://developer.apple.com/documentation/quartzcore/cametallayer/presentswithtransaction),
    /// and requires the `macos-window-resize-jitter-fix` feature. It adds a frame of latency.
    /// It does nothing on other platforms.
    ///
    /// Call this after [`Self::set_window`] for the viewport, since it does nothing for a
    /// viewport that has no surface yet.
    ///
    /// The surface is reconfigured before the next paint.
    ///
    /// This is cheap to call every frame.
    pub fn set_present_with_transaction(
        &mut self,
        viewport_id: ViewportId,
        present_with_transaction: bool,
    ) {
        let Some(surface) = self.surfaces.get_mut(&viewport_id) else {
            return;
        };
        if surface.present_with_transaction == present_with_transaction {
            return;
        }

        surface.present_with_transaction = present_with_transaction;
        surface.update_present_with_transaction();
        surface.needs_reconfigure = true;
    }

    /// The alpha mode for `surface`. If `transparent`, it is one that keeps the alpha, if the
    /// surface supports one.
    fn alpha_mode(
        surface: &wgpu::Surface<'static>,
        render_state: &RenderState,
        transparent: bool,
    ) -> wgpu::CompositeAlphaMode {
        if !transparent {
            return wgpu::CompositeAlphaMode::Auto;
        }
        let supported_alpha_modes = surface.get_capabilities(&render_state.adapter).alpha_modes;
        // Prefer pre multiplied over post multiplied!
        if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            log::warn!(
                "A transparent surface was requested, but the active wgpu surface does not support a `CompositeAlphaMode` with transparency."
            );
            wgpu::CompositeAlphaMode::Auto
        }
    }

    // Runtime entry points keep the original fatal contract, independent of
    // whether the startup presentation observer is still pending.
    fn configure_surface(
        surface_state: &SurfaceState,
        render_state: &RenderState,
        config: &WgpuConfiguration,
        viewport_id: ViewportId,
        observe_startup: bool,
    ) {
        Self::try_configure_surface(
            surface_state,
            render_state,
            config,
            viewport_id,
            observe_startup,
            SurfaceConfigurationFailure::Runtime,
        )
        .expect("runtime surface configuration is fatal");
    }

    fn try_configure_surface(
        surface_state: &SurfaceState,
        render_state: &RenderState,
        config: &WgpuConfiguration,
        viewport_id: ViewportId,
        observe_startup: bool,
        failure: SurfaceConfigurationFailure,
    ) -> Result<(), crate::WgpuError> {
        profiling::function_scope!();

        let SurfaceConfig {
            present_mode,
            desired_maximum_frame_latency,
        } = config.surface;

        // Transaction presentation can hold a drawable until the transaction commits. Keep the
        // configured low-latency path normally, but use three Metal drawables while presenting
        // with a transaction. Otherwise the frame rate drops to a fraction.
        #[cfg(all(target_os = "macos", feature = "macos-window-resize-jitter-fix"))]
        let desired_maximum_frame_latency =
            if surface_state.resizing || surface_state.present_with_transaction {
                Some(desired_maximum_frame_latency.unwrap_or(2).max(2))
            } else {
                desired_maximum_frame_latency
            };

        let width = surface_state.width;
        let height = surface_state.height;

        let observe = viewport_id == ViewportId::ROOT && observe_startup;
        if observe {
            config.startup_begin(StartupGpuStage::SurfaceCapabilities);
        }
        let default_config =
            surface_state
                .surface
                .get_default_config(&render_state.adapter, width, height);
        let default_config = require_surface_configuration(
            default_config,
            &render_state.adapter.get_info(),
            config,
            observe,
            failure,
        )?;
        let mut surf_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: render_state.target_format,
            present_mode,
            alpha_mode: surface_state.alpha_mode,
            view_formats: vec![render_state.target_format],
            ..default_config
        };

        if let Some(desired_maximum_frame_latency) = desired_maximum_frame_latency {
            surf_config.desired_maximum_frame_latency = desired_maximum_frame_latency;
        }

        if observe {
            config.startup_begin(StartupGpuStage::SurfaceConfigure);
        }
        surface_state
            .surface
            .configure(&render_state.device, &surf_config);
        if observe {
            config.startup_end(StartupGpuStage::SurfaceConfigure, true);
        }
        Ok(())
    }

    /// Drop the existing [`wgpu::Surface`] for `viewport_id` and create a fresh one for the
    /// given window via [`wgpu::Instance::create_surface`], then configure it.
    ///
    /// Used to recover from [`wgpu::CurrentSurfaceTexture::Lost`], where reconfiguring the
    /// existing surface object cannot recover.
    fn recreate_surface(
        &mut self,
        viewport_id: ViewportId,
        window: &Arc<winit::window::Window>,
    ) -> Result<(), crate::WgpuError> {
        profiling::function_scope!();

        let Some(old_state) = self.surfaces.remove(&viewport_id) else {
            return Ok(());
        };
        release_display_color_pass(&self.context, &mut self.display_color_passes, viewport_id);

        // DXGI allows only one flip-model swap chain per HWND. End the old surface before
        // configuring its replacement; keep only the already validated size/owner values.
        let (width, height, resizing, transparent, present_with_transaction) = (
            old_state.width,
            old_state.height,
            old_state.resizing,
            old_state.transparent,
            old_state.present_with_transaction,
        );
        #[cfg(windows)]
        let hwnd = old_state.hwnd;
        drop(old_state);

        let surface = self.instance.create_surface(Arc::clone(window))?;
        self.install_surface(
            surface,
            viewport_id,
            width,
            height,
            resizing,
            transparent,
            #[cfg(windows)]
            hwnd,
            SurfaceConfigurationFailure::Runtime,
        )?;
        self.set_present_with_transaction(viewport_id, present_with_transaction);
        Ok(())
    }

    /// Updates (or clears) the [`winit::window::Window`] associated with the [`Painter`]
    ///
    /// This creates a [`wgpu::Surface`] for the given Window (as well as initializing render
    /// state if needed) that is used for egui rendering.
    ///
    /// This must be called before trying to render via
    /// [`paint_and_update_textures`](Self::paint_and_update_textures)
    ///
    /// # Portability
    ///
    /// _In particular it's important to note that on Android a it's only possible to create
    /// a window surface between `Resumed` and `Paused` lifecycle events, and Winit will panic on
    /// attempts to query the raw window handle while paused._
    ///
    /// On Android [`set_window`](Self::set_window) should be called with `Some(window)` for each
    /// `Resumed` event and `None` for each `Paused` event. Currently, on all other platforms
    /// [`set_window`](Self::set_window) may be called with `Some(window)` as soon as you have a
    /// valid [`winit::window::Window`].
    ///
    /// # Errors
    /// If the provided wgpu configuration does not match an available device.
    pub async fn set_window(
        &mut self,
        viewport_id: ViewportId,
        window: Option<Arc<winit::window::Window>>,
    ) -> Result<(), crate::WgpuError> {
        profiling::scope!("Painter::set_window"); // profile_function gives bad names for async functions

        if let Some(window) = window {
            if !self.surfaces.contains_key(&viewport_id) {
                let observe = viewport_id == ViewportId::ROOT && self.startup_present.pending();
                if observe {
                    self.config.startup_begin(StartupGpuStage::SurfaceCreate);
                }
                let surface = self.instance.create_surface(Arc::clone(&window));
                if observe {
                    self.config
                        .startup_end(StartupGpuStage::SurfaceCreate, surface.is_ok());
                }
                let surface = surface?;
                self.add_surface(surface, viewport_id, &window).await?;
            }
        } else {
            self.remove_viewport(viewport_id);
        }
        Ok(())
    }

    /// Updates (or clears) the [`winit::window::Window`] associated with the [`Painter`] without taking ownership of the window.
    ///
    /// Like [`set_window`](Self::set_window) except:
    ///
    /// # Safety
    /// The user is responsible for ensuring that the window is alive for as long as it is set.
    pub async unsafe fn set_window_unsafe(
        &mut self,
        viewport_id: ViewportId,
        window: Option<&winit::window::Window>,
    ) -> Result<(), crate::WgpuError> {
        profiling::scope!("Painter::set_window_unsafe"); // profile_function gives bad names for async functions

        if let Some(window) = window {
            if !self.surfaces.contains_key(&viewport_id) {
                let observe = viewport_id == ViewportId::ROOT && self.startup_present.pending();
                if observe {
                    self.config.startup_begin(StartupGpuStage::SurfaceCreate);
                }
                let surface =
                    (|| unsafe {
                        Ok::<_, crate::WgpuError>(self.instance.create_surface_unsafe(
                            wgpu::SurfaceTargetUnsafe::from_window(&window)?,
                        )?)
                    })();
                if observe {
                    self.config
                        .startup_end(StartupGpuStage::SurfaceCreate, surface.is_ok());
                }
                let surface = surface?;
                self.add_surface(surface, viewport_id, window).await?;
            }
        } else {
            self.remove_viewport(viewport_id);
        }
        Ok(())
    }

    fn remove_viewport(&mut self, viewport_id: ViewportId) {
        release_display_color_pass(&self.context, &mut self.display_color_passes, viewport_id);
        // Windows size constraints deliberately survive surface removal. The same HWND and
        // Painter use a fixed device limit; value-only subclass refdata lives until NCDESTROY.
        remove_viewport_resources(
            viewport_id,
            &mut self.surfaces,
            &mut self.depth_texture_view,
            &mut self.msaa_texture_view,
        );
    }

    async fn add_surface(
        &mut self,
        surface: wgpu::Surface<'static>,
        viewport_id: ViewportId,
        window: &winit::window::Window,
    ) -> Result<(), crate::WgpuError> {
        let failure =
            SurfaceConfigurationFailure::for_install(viewport_id, self.render_state.is_none());
        if self.render_state.is_none() {
            let render_state =
                RenderState::create(&self.config, &self.instance, Some(&surface), self.options)
                    .await?;
            self.render_state = Some(render_state);
        }
        #[cfg(windows)]
        let (hwnd, size) = (|| {
            use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
            let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
                return Err(std::io::Error::other("expected a Win32 surface window").into());
            };
            let hwnd = handle.hwnd.get();
            let limit = self
                .render_state
                .as_ref()
                .unwrap()
                .device
                .limits()
                .max_texture_dimension_2d;
            crate::window_size_limit::register(hwnd, limit)?;
            Ok::<_, crate::WgpuError>((hwnd, crate::window_size_limit::enforce(hwnd, limit)?))
        })()
        .inspect_err(|error| {
            log::error!(target: crate::window_size_limit::LOG_TARGET,
                "Failed to attach constrained surface window for {viewport_id:?}: {error}"
            );
        })?;
        #[cfg(not(windows))]
        let size = surface_size(window);
        self.install_surface(
            surface,
            viewport_id,
            size.width,
            size.height,
            false,
            self.support_transparent_backbuffer,
            #[cfg(windows)]
            hwnd,
            failure,
        )?;
        Ok(())
    }

    /// Inserts a freshly created surface into [`Self::surfaces`] and configures it.
    ///
    /// Render state must already be initialised before calling this.
    // NOTE: The same assumption is already required by `resize_and_generate_depth_texture_view_and_msaa_view`.
    fn install_surface(
        &mut self,
        surface: wgpu::Surface<'static>,
        viewport_id: ViewportId,
        width: u32,
        height: u32,
        resizing: bool,
        transparent: bool,
        #[cfg(windows)] hwnd: isize,
        failure: SurfaceConfigurationFailure,
    ) -> Result<(), crate::WgpuError> {
        if failure == SurfaceConfigurationFailure::InitialRoot && (width == 0 || height == 0) {
            let render_state = self
                .render_state
                .as_ref()
                .expect("render state initialized before surface installation");
            let observe = viewport_id == ViewportId::ROOT && self.startup_present.pending();
            if observe {
                self.config
                    .startup_begin(StartupGpuStage::SurfaceCapabilities);
            }
            require_surface_configuration(
                surface.get_default_config(&render_state.adapter, width.max(1), height.max(1)),
                &render_state.adapter.get_info(),
                &self.config,
                observe,
                failure,
            )?;
        }
        let alpha_mode = {
            // Panic: We use the same failure mode as `resize_and_generate_depth_texture_view_and_msaa_view`
            let render_state = self
                .render_state
                .as_ref()
                .expect("install_surface called before render_state initialization");
            if transparent {
                let observe = viewport_id == ViewportId::ROOT && self.startup_present.pending();
                if observe {
                    self.config
                        .startup_begin(StartupGpuStage::SurfaceCapabilities);
                }
                let supported_alpha_modes =
                    surface.get_capabilities(&render_state.adapter).alpha_modes;
                if observe {
                    self.config
                        .startup_end(StartupGpuStage::SurfaceCapabilities, true);
                }
                // Prefer pre multiplied over post multiplied!
                if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                    wgpu::CompositeAlphaMode::PreMultiplied
                } else if supported_alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied)
                {
                    wgpu::CompositeAlphaMode::PostMultiplied
                } else {
                    log::warn!(
                        "Transparent window was requested, but the active wgpu surface does not support a `CompositeAlphaMode` with transparency."
                    );
                    wgpu::CompositeAlphaMode::Auto
                }
            } else {
                wgpu::CompositeAlphaMode::Auto
            }
        };
        self.surfaces.insert(
            viewport_id,
            SurfaceState {
                surface,
                #[cfg(windows)]
                hwnd,
                transparent,
                width,
                height,
                alpha_mode,
                resizing,
                present_with_transaction: false,
                needs_reconfigure: false,
                needs_recreate: false,
            },
        );
        let Some(width) = NonZeroU32::new(width) else {
            log::debug!("The window width was zero; skipping generate textures");
            return Ok(());
        };
        let Some(height) = NonZeroU32::new(height) else {
            log::debug!("The window height was zero; skipping generate textures");
            return Ok(());
        };
        self.try_resize_and_generate_depth_texture_view_and_msaa_view(
            viewport_id,
            width,
            height,
            failure,
        )
    }

    /// Returns the maximum texture dimension supported if known
    ///
    /// This API will only return a known dimension after `set_window()` has been called
    /// at least once, since the underlying device and render state are initialized lazily
    /// once we have a window (that may determine the choice of adapter/device).
    pub fn max_texture_side(&self) -> Option<usize> {
        self.render_state
            .as_ref()
            .map(|rs| rs.device.limits().max_texture_dimension_2d as usize)
    }

    fn resize_and_generate_depth_texture_view_and_msaa_view(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
    ) {
        self.try_resize_and_generate_depth_texture_view_and_msaa_view(
            viewport_id,
            width_in_pixels,
            height_in_pixels,
            SurfaceConfigurationFailure::Runtime,
        )
        .expect("runtime surface configuration is fatal");
    }

    fn try_resize_and_generate_depth_texture_view_and_msaa_view(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
        failure: SurfaceConfigurationFailure,
    ) -> Result<(), crate::WgpuError> {
        profiling::function_scope!();

        let width = width_in_pixels.get();
        let height = height_in_pixels.get();

        let render_state = self.render_state.as_ref().unwrap();
        #[cfg(windows)]
        let (width, height) = {
            let limit = render_state.device.limits().max_texture_dimension_2d;
            if width > limit || height > limit {
                // A caller can bypass WINDOWPOSCHANGING with SWP_NOSENDCHANGING. Correct
                // the actual window once, never configure a surface-only clipped size.
                let hwnd = self.surfaces.get(&viewport_id).unwrap().hwnd;
                match crate::window_size_limit::enforce(hwnd, limit) {
                    Ok(size) => (size.width, size.height),
                    Err(error) => {
                        log::error!(target: crate::window_size_limit::LOG_TARGET,
                            "Failed to constrain surface window for {viewport_id:?}: {error}"
                        );
                        self.remove_viewport(viewport_id);
                        return Ok(());
                    }
                }
            } else {
                (width, height)
            }
        };
        let surface_state = self.surfaces.get_mut(&viewport_id).unwrap();

        surface_state.width = width;
        surface_state.height = height;

        // Native correction can reveal a minimized (zero-sized) client. All later direct
        // reconfigure paths use only these validated dimensions, including Lost recreation.
        #[cfg(windows)]
        if width == 0 || height == 0 {
            return Ok(());
        }

        Self::try_configure_surface(
            surface_state,
            render_state,
            &self.config,
            viewport_id,
            self.startup_present.pending(),
            failure,
        )?;

        if let Some(depth_format) = self.options.depth_stencil_format {
            self.depth_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_depth_texture"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: self.options.msaa_samples.max(1),
                        dimension: wgpu::TextureDimension::D2,
                        format: depth_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[depth_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        }

        if let Some(render_state) = (self.options.msaa_samples > 1)
            .then_some(self.render_state.as_ref())
            .flatten()
        {
            let texture_format = render_state.target_format;
            self.msaa_texture_view.insert(
                viewport_id,
                render_state
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("egui_msaa_texture"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: self.options.msaa_samples.max(1),
                        dimension: wgpu::TextureDimension::D2,
                        format: texture_format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[texture_format],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            );
        }
        Ok(())
    }

    /// Handles changes of the resizing state.
    ///
    /// Should be called prior to the first [`Painter::on_window_resized`] call and after the last in
    /// the chain. Used to apply platform-specific logic, e.g. OSX Metal window resize jitter fix.
    pub fn on_window_resize_state_change(&mut self, viewport_id: ViewportId, resizing: bool) {
        profiling::function_scope!();

        let Some(state) = self.surfaces.get_mut(&viewport_id) else {
            return;
        };
        if state.resizing == resizing {
            if resizing {
                log::debug!(
                    "Painter::on_window_resize_state_change() redundant call while resizing"
                );
            } else {
                log::debug!(
                    "Painter::on_window_resize_state_change() redundant call after resizing"
                );
            }
            return;
        }

        // Set before reconfiguring so macOS live resize uses the temporary latency bump above.
        state.resizing = resizing;
        state.update_present_with_transaction();

        #[cfg(all(target_os = "macos", feature = "macos-window-resize-jitter-fix"))]
        if let Some(render_state) = &self.render_state {
            Self::configure_surface(
                state,
                render_state,
                &self.config,
                viewport_id,
                self.startup_present.pending(),
            );
        }
    }

    pub fn on_window_resized(
        &mut self,
        viewport_id: ViewportId,
        width_in_pixels: NonZeroU32,
        height_in_pixels: NonZeroU32,
    ) {
        profiling::function_scope!();

        if self.surfaces.contains_key(&viewport_id) {
            self.resize_and_generate_depth_texture_view_and_msaa_view(
                viewport_id,
                width_in_pixels,
                height_in_pixels,
            );
        } else {
            log::warn!(
                "Ignoring window resize notification with no surface created via Painter::set_window()"
            );
        }
    }

    /// Deliver texture updates even when there is no frame to paint.
    ///
    /// If the renderer is not initialized the delta is unchanged: the caller's existing
    /// pending owner must retain it. Otherwise sets are drained, uploads submitted, then frees
    /// drained. This shares the same completion owner as every paint exit.
    pub fn apply_textures_delta(&mut self, textures_delta: &mut epaint::textures::TexturesDelta) {
        let _probe = DeliveryProbe::new(
            "no_paint",
            ViewportId::ROOT,
            false,
            textures_delta,
            if self.render_state.is_some() {
                PaintOutcome::AppliedWithoutPaint
            } else {
                PaintOutcome::RenderStateAbsent
            },
        );
        let _delivery = TextureDelivery::begin(
            self.render_state.as_ref(),
            textures_delta,
            crate::atlas_diag::Site::AppliedNoPaint,
            None,
        );
    }

    /// Returns two things:
    ///
    /// The approximate number of seconds spent on vsync-waiting (if any),
    /// and the captures captured screenshot if it was requested.
    ///
    /// If `capture_data` isn't empty, a screenshot will be captured.
    #[expect(clippy::too_many_arguments)]
    pub fn paint_and_update_textures(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &mut epaint::textures::TexturesDelta,
        capture_data: Vec<egui::ScreenshotCallback>,
        window: &Arc<winit::window::Window>,
    ) -> f32 {
        self.paint_and_update_textures_with_startup_tag(
            viewport_id,
            pixels_per_point,
            clear_color,
            clipped_primitives,
            textures_delta,
            capture_data,
            window,
            None,
        )
    }

    /// Like [`Self::paint_and_update_textures`], with the accepted root pass tag.
    #[expect(clippy::too_many_arguments)]
    pub fn paint_and_update_textures_with_startup_tag(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &mut epaint::textures::TexturesDelta,
        capture_data: Vec<egui::ScreenshotCallback>,
        window: &Arc<winit::window::Window>,
        startup_tag: Option<RootStartupFrameTag>,
    ) -> f32 {
        self.paint_and_update_textures_impl(
            viewport_id,
            pixels_per_point,
            clear_color,
            clipped_primitives,
            textures_delta,
            capture_data,
            Some(window),
            startup_tag,
        )
    }

    #[expect(clippy::too_many_arguments)]
    fn paint_and_update_textures_impl(
        &mut self,
        viewport_id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &mut epaint::textures::TexturesDelta,
        capture_data: Vec<egui::ScreenshotCallback>,
        window: Option<&Arc<winit::window::Window>>,
        startup_tag: Option<RootStartupFrameTag>,
    ) -> f32 {
        profiling::function_scope!();
        let observe = self.config.startup_diagnostics.is_some()
            && self.startup_present.observes(viewport_id, startup_tag);
        let capture = !capture_data.is_empty();
        if crate::display_color_transform(&self.context).is_none() {
            release_display_color_passes(&self.context, &mut self.display_color_passes, |_| true);
        }
        if capture && crate::atlas_diag::capture_probe_active() {
            crate::atlas_diag::log_line(safe_format!(
                "[capture-probe] wgpu_capture_begin viewport={} requests={}",
                crate::atlas_diag::viewport_number(viewport_id),
                capture_data.len()
            ));
        }
        let mut probe = DeliveryProbe::new(
            "paint",
            viewport_id,
            capture,
            textures_delta,
            PaintOutcome::RenderStateAbsent,
        );
        let mut vsync_sec = 0.0;
        // mIV §1.827: ROOT paint stage diagnostics (off unless the app's perf log is on).
        let mut diag_clock = (viewport_id == ViewportId::ROOT
            && crate::frame_diag::root_pass_active())
        .then(|| crate::frame_diag::PaintClock::start(clipped_primitives, textures_delta));

        // If the previous frame produced `CurrentSurfaceTexture::Lost`, the action match
        // below set `needs_recreate`. Recreate the surface now, before re-borrowing
        // `self.render_state` / `self.surfaces` for the rest of the paint.
        if self
            .surfaces
            .get(&viewport_id)
            .is_some_and(|s| s.needs_recreate)
            && let Some(window) = window
            && let Err(err) = self.recreate_surface(viewport_id, window)
        {
            log::error!("Failed to recreate surface for {viewport_id:?}: {err}");
            probe.outcome = PaintOutcome::SurfaceRecreationFailed;
            // Keep this paint batch's diagnostic site while sharing the non-paint completion owner.
            let _delivery = TextureDelivery::begin(
                self.render_state.as_ref(),
                textures_delta,
                crate::atlas_diag::Site::AppliedPaint,
                observe.then_some(&self.config),
            );
            return vsync_sec;
        }

        let delivery = TextureDelivery::begin(
            self.render_state.as_ref(),
            textures_delta,
            crate::atlas_diag::Site::AppliedPaint,
            observe.then_some(&self.config),
        );
        let Some(mut delivery) = delivery else {
            return vsync_sec;
        };
        if let Some(clock) = &mut diag_clock {
            clock.stages.textures_ms = clock.lap();
        }
        let render_state = delivery.render_state;
        probe.outcome = PaintOutcome::SurfaceAbsent;

        let Some(surface_state) = self.surfaces.get_mut(&viewport_id) else {
            return vsync_sec;
        };

        #[cfg(windows)]
        if surface_state.width == 0 || surface_state.height == 0 {
            return vsync_sec;
        }

        probe.outcome = PaintOutcome::Skipped;
        if observe {
            self.config.startup_begin(StartupGpuStage::Buffers);
        }
        let mut encoder =
            render_state
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("encoder"),
                });

        // Upload all resources for the GPU.
        let screen_descriptor = renderer::ScreenDescriptor {
            size_in_pixels: [surface_state.width, surface_state.height],
            pixels_per_point,
        };

        let user_cmd_bufs = {
            let mut renderer = render_state.renderer.write();
            renderer.update_buffers(
                &render_state.device,
                &render_state.queue,
                &mut encoder,
                clipped_primitives,
                &screen_descriptor,
            )
        };

        // update_buffers may have queued new writes after the last mipmap submission.
        delivery.queue_needs_submit = true;
        if let Some(clock) = &mut diag_clock {
            clock.stages.buffers_ms = clock.lap();
        }
        if observe {
            self.config.startup_end(StartupGpuStage::Buffers, true);
        }
        if surface_state.needs_reconfigure {
            Self::configure_surface(
                surface_state,
                render_state,
                &self.config,
                viewport_id,
                self.startup_present.pending(),
            );
            surface_state.needs_reconfigure = false;
        }

        let output_frame = {
            profiling::scope!("get_current_texture");
            // This is what vsync-waiting happens on my Mac.
            let start = web_time::Instant::now();
            if observe {
                self.config.startup_begin(StartupGpuStage::SurfaceAcquire);
            }
            let output_frame = surface_state.surface.get_current_texture();
            if observe {
                self.config.startup_end(
                    StartupGpuStage::SurfaceAcquire,
                    matches!(
                        output_frame,
                        wgpu::CurrentSurfaceTexture::Success(_)
                            | wgpu::CurrentSurfaceTexture::Suboptimal(_)
                    ),
                );
            }
            vsync_sec += start.elapsed().as_secs_f32();
            output_frame
        };
        if let Some(clock) = &mut diag_clock {
            clock.stages.acquire_ms = clock.lap();
        }

        // `None` when there is no frame to present to. A capture is rendered to its own
        // texture and copied back to the cpu, so it is served even then — that is how a hidden
        // window, which the compositor gives no surface texture, is screenshotted at all.
        let output_frame = match output_frame {
            wgpu::CurrentSurfaceTexture::Success(frame) => Some(frame),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                surface_state.needs_reconfigure = true;
                Some(frame)
            }
            other => {
                match (*self.config.on_surface_status)(&other) {
                    SurfaceErrorAction::Reconfigure => {
                        probe.outcome = PaintOutcome::SurfaceReconfigured;
                        Self::configure_surface(
                            surface_state,
                            render_state,
                            &self.config,
                            viewport_id,
                            self.startup_present.pending(),
                        );
                        self.context.request_repaint_of(viewport_id);
                    }
                    SurfaceErrorAction::RecreateSurface => {
                        probe.outcome = PaintOutcome::SurfaceRecreated;
                        // Because of ownership, I could not find an easy way to do a full recovery here,
                        // as that would involve dropping the old surface and creating a new one.
                        // For now, we defer the recreation to the beginning of the next frame (which
                        // we ensure to arrive via `request_repaint_of`). A cleaner solution would be
                        // to untangle the ownership of `RenderState`.
                        surface_state.needs_recreate = true;
                        self.context.request_repaint_of(viewport_id);
                    }
                    SurfaceErrorAction::SkipFrame => {}
                }
                if !capture {
                    return vsync_sec;
                }
                None
            }
        };

        if observe {
            self.config.startup_begin(StartupGpuStage::Encode);
        }
        let (size, format) = output_frame.as_ref().map_or(
            (
                wgpu::Extent3d {
                    width: surface_state.width,
                    height: surface_state.height,
                    depth_or_array_layers: 1,
                },
                render_state.target_format,
            ),
            |frame| (frame.texture.size(), frame.texture.format()),
        );
        if size.width == 0 || size.height == 0 {
            log::warn!("Cannot render a zero-sized surface");
            probe.outcome = PaintOutcome::CaptureZeroSized;
            return vsync_sec;
        }
        let capture_buffer = encode_painter_frame(
            &self.context,
            &mut self.display_color_passes,
            &mut self.screen_capture_state,
            &mut encoder,
            PainterFrame {
                viewport: viewport_id,
                render_state,
                size,
                format,
                output: output_frame.as_ref().map(|frame| &frame.texture),
                options: self.options,
                msaa_view: self.msaa_texture_view.get(&viewport_id),
                depth_view: self.depth_texture_view.get(&viewport_id),
                clear_color,
                clipped_primitives,
                screen_descriptor: &screen_descriptor,
                capture,
            },
        );

        let encoded = {
            profiling::scope!("CommandEncoder::finish");
            encoder.finish()
        };
        if let Some(clock) = &mut diag_clock {
            clock.stages.encode_ms = clock.lap();
        }

        if observe {
            self.config.startup_end(StartupGpuStage::Encode, true);
        }
        // Submit the commands: both the main buffer and user-defined ones.
        {
            profiling::scope!("Queue::submit");
            // wgpu doesn't document where vsync can happen. Maybe here?
            let start = web_time::Instant::now();
            if observe {
                self.config.startup_begin(StartupGpuStage::QueueSubmit);
            }
            delivery.submit(core::iter::chain(user_cmd_bufs, [encoded]));
            if observe {
                self.config.startup_end(StartupGpuStage::QueueSubmit, true);
            }
            vsync_sec += start.elapsed().as_secs_f32();
        };
        if let Some(clock) = &mut diag_clock {
            clock.stages.submit_ms = clock.lap();
        }

        probe.outcome = if output_frame.is_some() {
            PaintOutcome::Submitted
        } else {
            PaintOutcome::CaptureOnly
        };
        // Complete frees after the real submission; early exits use the same owner.
        drop(delivery);
        if let Some(clock) = &mut diag_clock {
            clock.stages.release_ms = clock.lap();
        }

        if let Some((capture_buffer, capture_texture)) = capture_buffer {
            if crate::atlas_diag::capture_probe_active() {
                crate::atlas_diag::log_line(safe_format!(
                    "[capture-probe] wgpu_capture_readback_queued viewport={}",
                    crate::atlas_diag::viewport_number(viewport_id)
                ));
            }
            CaptureState::read_texture_rgba_with_viewport(
                &capture_texture,
                capture_buffer,
                capture_data,
                Some(viewport_id),
            );
        }

        let presented = complete_painter_presentation(
            &self.context,
            viewport_id,
            output_frame,
            |output_frame| {
                if let Some(window) = window {
                    window.pre_present_notify();
                }

                profiling::scope!("present");
                // wgpu doesn't document where vsync can happen. Maybe here?
                let start = web_time::Instant::now();
                if observe {
                    self.config.startup_begin(StartupGpuStage::Present);
                }
                render_state.queue.present(output_frame);
                start
            },
            |_| {
                if observe {
                    self.config.startup_end(StartupGpuStage::Present, true);
                    if let Some(event) = self.startup_present.returned(viewport_id, startup_tag) {
                        self.config.startup_event(event);
                    }
                }
            },
        );
        if let Some(start) = presented {
            vsync_sec += start.elapsed().as_secs_f32();
        }
        if let Some(clock) = &mut diag_clock {
            clock.stages.present_ms = clock.lap();
            clock.stages.presented = presented.is_some();
        }

        vsync_sec
    }

    pub fn gc_viewports(&mut self, active_viewports: &ViewportIdSet) {
        release_display_color_passes(&self.context, &mut self.display_color_passes, |id| {
            !active_viewports.contains(&id)
        });
        self.surfaces.retain(|id, _| active_viewports.contains(id));
        self.depth_texture_view
            .retain(|id, _| active_viewports.contains(id));
        self.msaa_texture_view
            .retain(|id, _| active_viewports.contains(id));
    }

    #[expect(clippy::needless_pass_by_ref_mut, clippy::unused_self)]
    pub fn destroy(&mut self) {
        // TODO(emilk): something here?
    }
}

/// Shared completion owner extending upstream's queue guard: early returns submit queued
/// writes, then release resources. A normal submit suppresses the fallback empty submit.
struct TextureDelivery<'a> {
    render_state: &'a RenderState,
    textures_delta: &'a mut epaint::textures::TexturesDelta,
    queue_needs_submit: bool,
    startup_observer: Option<&'a WgpuConfiguration>,
    observation: Option<crate::texture_delivery::DeliveryObservation>,
}

impl<'a> TextureDelivery<'a> {
    fn begin(
        render_state: Option<&'a RenderState>,
        textures_delta: &'a mut epaint::textures::TexturesDelta,
        site: crate::atlas_diag::Site,
        startup_observer: Option<&'a WgpuConfiguration>,
    ) -> Option<Self> {
        if let Some(observer) = startup_observer {
            observer.startup_begin(StartupGpuStage::TextureDelivery);
        }
        let Some(render_state) = render_state else {
            if let Some(observer) = startup_observer {
                observer.startup_end(StartupGpuStage::TextureDelivery, false);
                // Preserve the finalization observation even when the pending owner retains
                // the entire batch because no renderer exists.
                observer.startup_begin(StartupGpuStage::TextureDelivery);
                observer.startup_end(StartupGpuStage::TextureDelivery, false);
            }
            return None;
        };
        // Preserve upstream's fallback submission unless an upload actually submits the queue.
        let mut queue_needs_submit = true;
        let mut observation = crate::texture_delivery::DeliveryObservation::begin();
        {
            let mut renderer = render_state.renderer.write();
            let diag_id = renderer.diag_id();
            let batch = crate::atlas_diag::begin_applied_batch(site, diag_id, textures_delta);
            #[expect(clippy::iter_over_hash_type)] // Each ID's delta order is preserved.
            for (id, image_deltas) in textures_delta.set.drain() {
                for image_delta in image_deltas {
                    let before = renderer.texture_size(&id);
                    let submission = renderer.update_texture_with_submission(
                        &render_state.device,
                        &render_state.queue,
                        id,
                        &image_delta,
                    );
                    match submission {
                        renderer::TextureUpdateSubmission::Unchanged => {}
                        renderer::TextureUpdateSubmission::Pending => queue_needs_submit = true,
                        renderer::TextureUpdateSubmission::Submitted => queue_needs_submit = false,
                    }
                    if !matches!(submission, renderer::TextureUpdateSubmission::Unchanged)
                        && let Some(observation) = observation.as_mut()
                    {
                        observation.record(
                            diag_id,
                            id,
                            &image_delta,
                            matches!(submission, renderer::TextureUpdateSubmission::Submitted),
                            site,
                        );
                    }
                    let after = renderer.texture_size(&id);
                    crate::atlas_diag::record_applied(id, diag_id, &image_delta, before, after);
                }
            }
            if batch.tracked() {
                crate::atlas_diag::flush("applying a texture delta batch");
            }
        }
        if let Some(observer) = startup_observer {
            observer.startup_end(StartupGpuStage::TextureDelivery, true);
        }
        Some(Self {
            render_state,
            textures_delta,
            queue_needs_submit,
            startup_observer,
            observation,
        })
    }

    fn submit(&mut self, commands: impl IntoIterator<Item = wgpu::CommandBuffer>) {
        self.render_state.queue.submit(commands);
        #[cfg(test)]
        SUBMISSION_COUNTS.with(|counts| {
            let mut next = counts.get();
            next.normal += 1;
            counts.set(next);
        });
        self.queue_needs_submit = false;
        if let Some(observation) = self.observation.as_mut() {
            observation.submitted();
        }
    }
}

impl Drop for TextureDelivery<'_> {
    fn drop(&mut self) {
        if let Some(observer) = self.startup_observer {
            observer.startup_begin(StartupGpuStage::TextureDelivery);
        }
        if self.queue_needs_submit {
            self.render_state.queue.submit([]);
            #[cfg(test)]
            SUBMISSION_COUNTS.with(|counts| {
                let mut next = counts.get();
                next.empty += 1;
                counts.set(next);
            });
        }
        // Mip generation may already have submitted the entire batch. Otherwise
        // the normal or fallback submit above has now completed the queue handoff.
        if let Some(observation) = self.observation.as_mut() {
            observation.submitted();
        }
        {
            let mut renderer = self.render_state.renderer.write();
            #[expect(clippy::iter_over_hash_type)]
            for id in self.textures_delta.free.drain() {
                renderer.free_texture(&id);
            }
        }
        if let Some(observer) = self.startup_observer {
            observer.startup_end(StartupGpuStage::TextureDelivery, true);
        }
    }
}

// Observe only actual returned submit calls, with no production state or queue added.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SubmissionCounts {
    normal: usize,
    empty: usize,
}

#[cfg(test)]
std::thread_local! {
    static SUBMISSION_COUNTS: std::cell::Cell<SubmissionCounts> = const { std::cell::Cell::new(SubmissionCounts { normal: 0, empty: 0 }) };
}

#[cfg(test)]
fn submission_counts() -> SubmissionCounts {
    SUBMISSION_COUNTS.with(std::cell::Cell::get)
}

/// Final presentation boundary, shared by real surface frames and offscreen painter tests.
/// The caller has already submitted commands and completed texture frees. Only a returned
/// present call publishes the pass number; capture-only work invokes neither callback.
fn complete_painter_presentation<T, R>(
    context: &Context,
    viewport: ViewportId,
    frame: Option<T>,
    present: impl FnOnce(T) -> R,
    completed: impl FnOnce(&R),
) -> Option<R> {
    let presented = crate::presented_pass::present_if_available(context, viewport, frame, present)?;
    completed(&presented);
    Some(presented)
}

/// The painter encode phase, independent of surface acquisition and presentation.
/// Tests use ordinary offscreen textures for the surface slot; production passes the
/// acquired surface texture. Texture-delivery submission remains owned by the caller.
struct PainterFrame<'a> {
    viewport: ViewportId,
    render_state: &'a RenderState,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
    output: Option<&'a wgpu::Texture>,
    options: RendererOptions,
    msaa_view: Option<&'a wgpu::TextureView>,
    depth_view: Option<&'a wgpu::TextureView>,
    clear_color: [f32; 4],
    clipped_primitives: &'a [epaint::ClippedPrimitive],
    screen_descriptor: &'a renderer::ScreenDescriptor,
    capture: bool,
}

fn encode_painter_frame(
    context: &Context,
    passes: &mut ViewportIdMap<crate::DisplayColorPass>,
    screen_capture_state: &mut Option<CaptureState>,
    encoder: &mut wgpu::CommandEncoder,
    frame: PainterFrame<'_>,
) -> Option<(wgpu::Buffer, wgpu::Texture)> {
    let viewport_id = frame.viewport;
    let render_state = frame.render_state;
    let mut display_transform = crate::display_color_transform(context);
    if display_transform.is_none() {
        release_display_color_passes(context, passes, |_| true);
    } else if let Err(error) = prepare_display_color_pass(
        context,
        passes,
        viewport_id,
        &render_state.device,
        frame.size,
        frame.format,
    ) {
        log::error!("Display color pass failed for {viewport_id:?}: {error}");
        release_display_color_pass(context, passes, viewport_id);
        crate::mark_display_color_failure(context);
        display_transform = None;
    }
    let mut capture_buffer = None;
    let mut encode_ms = None;
    {
        let renderer = render_state.renderer.read();
        let target_texture = if display_transform.is_some() {
            passes[&viewport_id].texture()
        } else if frame.capture {
            if screen_capture_state
                .as_ref()
                .is_some_and(|state| state.texture.format() != frame.format)
            {
                *screen_capture_state = None;
            }
            let capture_state = screen_capture_state.get_or_insert_with(|| {
                CaptureState::new(&render_state.device, frame.size, frame.format)
            });
            capture_state.update(&render_state.device, frame.size);
            &capture_state.texture
        } else {
            frame.output?
        };
        let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let (view, resolve_target) = (frame.options.msaa_samples > 1)
            .then_some(frame.msaa_view)
            .flatten()
            .map_or((&target_view, None), |texture_view| {
                (texture_view, Some(&target_view))
            });

        let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui_render"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: frame.clear_color[0] as f64,
                        g: frame.clear_color[1] as f64,
                        b: frame.clear_color[2] as f64,
                        a: frame.clear_color[3] as f64,
                    }),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: frame.depth_view.map(|view| {
                wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: frame
                        .options
                        .depth_stencil_format
                        .is_some_and(|depth_stencil_format| depth_stencil_format.has_depth_aspect())
                        .then_some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            // It is very unlikely that the depth buffer is needed after egui finished rendering
                            // so no need to store it. (this can improve performance on tiling GPUs like mobile chips or Apple Silicon)
                            store: wgpu::StoreOp::Discard,
                        }),
                    stencil_ops: frame
                        .options
                        .depth_stencil_format
                        .is_some_and(|depth_stencil_format| {
                            depth_stencil_format.has_stencil_aspect()
                        })
                        .then_some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0),
                            store: wgpu::StoreOp::Discard,
                        }),
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // Forgetting the pass' lifetime means that we are no longer compile-time protected from
        // runtime errors caused by accessing the parent encoder before the render pass is dropped.
        // Since we don't pass it on to the renderer, we should be perfectly safe against this mistake here!
        renderer.render(
            &mut render_pass.forget_lifetime(),
            frame.clipped_primitives,
            frame.screen_descriptor,
        );

        if let Some(transform) = display_transform {
            let pass = &passes[&viewport_id];
            let target = frame
                .output
                .map(|texture| texture.create_view(&Default::default()));
            (capture_buffer, encode_ms) = encode_display_color_frame(
                pass,
                &render_state.device,
                &render_state.queue,
                encoder,
                target.as_ref(),
                transform,
                frame.capture,
            );
        } else if frame.capture {
            let capture_state = screen_capture_state
                .as_ref()
                .expect("capture target prepared");
            capture_buffer = Some((
                CaptureState::copy_texture_to_buffer(
                    &render_state.device,
                    &capture_state.texture,
                    encoder,
                ),
                capture_state.texture.clone(),
            ));
            if let Some(output) = frame.output {
                capture_state.blit(encoder, &output.create_view(&Default::default()));
            }
        }
    }
    if let Some(cpu_ms) = encode_ms {
        emit_display_color_event(
            context,
            passes,
            crate::DisplayColorEventKind::Encoded,
            viewport_id,
            frame.size,
            cpu_ms,
            false,
        );
    }
    capture_buffer
}

fn prepare_display_color_pass(
    context: &Context,
    passes: &mut ViewportIdMap<crate::DisplayColorPass>,
    viewport: ViewportId,
    device: &wgpu::Device,
    size: wgpu::Extent3d,
    format: wgpu::TextureFormat,
) -> Result<(), String> {
    if passes
        .get(&viewport)
        .is_some_and(|pass| pass.texture().format() != format)
    {
        release_display_color_pass(context, passes, viewport);
    }
    let old_size = passes.get(&viewport).map(|pass| pass.texture().size());
    if let Some(pass) = passes.get_mut(&viewport) {
        pass.update(device, size)?;
    } else {
        passes.insert(
            viewport,
            crate::DisplayColorPass::new(device, size, format)?,
        );
    }
    if old_size != Some(size) {
        if let Some(old_size) = old_size {
            // The new texture already replaced the old one. Publish the logical release
            // before its allocation, without exposing or retaining either texture handle.
            emit_display_color_event(
                context,
                passes,
                crate::DisplayColorEventKind::Released,
                viewport,
                old_size,
                0.0,
                true,
            );
        }
        emit_display_color_event(
            context,
            passes,
            crate::DisplayColorEventKind::Allocated,
            viewport,
            size,
            0.0,
            false,
        );
    }
    Ok(())
}

fn release_display_color_pass(
    context: &Context,
    passes: &mut ViewportIdMap<crate::DisplayColorPass>,
    viewport: ViewportId,
) {
    if let Some(pass) = passes.remove(&viewport) {
        let size = pass.texture().size();
        drop(pass);
        emit_display_color_event(
            context,
            passes,
            crate::DisplayColorEventKind::Released,
            viewport,
            size,
            0.0,
            false,
        );
    }
}

fn release_display_color_passes(
    context: &Context,
    passes: &mut ViewportIdMap<crate::DisplayColorPass>,
    remove: impl Fn(ViewportId) -> bool,
) {
    let ids: Vec<_> = passes.keys().copied().filter(|id| remove(*id)).collect();
    for id in ids {
        release_display_color_pass(context, passes, id);
    }
}

fn emit_display_color_event(
    context: &Context,
    passes: &ViewportIdMap<crate::DisplayColorPass>,
    kind: crate::DisplayColorEventKind,
    viewport: ViewportId,
    size: wgpu::Extent3d,
    cpu_ms: f64,
    exclude_replacement: bool,
) {
    if let Some(observer) = crate::display_color::display_color_observer(context) {
        let mut count = passes.len();
        let mut bytes: u64 = passes
            .values()
            .map(|pass| u64::from(pass.texture().width()) * u64::from(pass.texture().height()) * 4)
            .sum();
        if exclude_replacement && let Some(replacement) = passes.get(&viewport) {
            count -= 1;
            bytes -= u64::from(replacement.texture().width())
                * u64::from(replacement.texture().height())
                * 4;
        }
        observer(crate::DisplayColorEvent {
            kind,
            viewport,
            size_in_pixels: [size.width, size.height],
            intermediate_count: count,
            intermediate_bytes: bytes,
            cpu_ms,
        });
    }
}

// Shared painter boundary: capture always reads the original, and a missing surface only
// suppresses proofing/presentation, never a requested capture.
fn encode_display_color_frame(
    pass: &crate::DisplayColorPass,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: Option<&wgpu::TextureView>,
    transform: crate::DisplayColorTransform,
    capture: bool,
) -> (Option<(wgpu::Buffer, wgpu::Texture)>, Option<f64>) {
    let readback = capture.then(|| {
        (
            CaptureState::copy_texture_to_buffer(device, pass.texture(), encoder),
            pass.texture().clone(),
        )
    });
    let cpu_ms = target.map(|target| {
        let start = web_time::Instant::now();
        pass.render(queue, encoder, target, transform);
        start.elapsed().as_secs_f64() * 1000.0
    });
    (readback, cpu_ms)
}

fn remove_viewport_resources<S, D, M>(
    viewport_id: ViewportId,
    surfaces: &mut ViewportIdMap<S>,
    depth_views: &mut ViewportIdMap<D>,
    msaa_views: &mut ViewportIdMap<M>,
) {
    surfaces.remove(&viewport_id);
    depth_views.remove(&viewport_id);
    msaa_views.remove(&viewport_id);
}

#[cfg(test)]
#[path = "winit_tests.rs"]
mod tests;

#[cfg(test)]
mod gpu_tests {
    use super::*;
    use epaint::{Color32, ColorImage, ImageDelta, TextureId, textures::TextureOptions};
    use std::{
        sync::{Mutex, mpsc},
        time::Duration,
    };

    // No window or application profile: the production painter encode phase receives
    // a regular offscreen texture in the acquired-surface slot.
    fn headless_painter(samples: u32, format: wgpu::TextureFormat) -> Painter {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut config = WgpuConfiguration::default();
        let crate::WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup else {
            unreachable!()
        };
        setup.instance_descriptor.backends = if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::PRIMARY
        };
        let options = RendererOptions {
            msaa_samples: samples,
            dithering: false,
            ..Default::default()
        };
        let mut painter = pollster::block_on(Painter::new(
            Context::default(),
            config.clone(),
            true,
            options,
        ));
        let mut state = pollster::block_on(RenderState::create(
            &config,
            &painter.instance,
            None,
            options,
        ))
        .expect("headless painter device required");
        state.target_format = format;
        state.renderer = Arc::new(epaint::mutex::RwLock::new(crate::Renderer::new(
            &state.device,
            format,
            options,
        )));
        painter.render_state = Some(state);
        painter
    }

    fn read_buffers(
        state: &RenderState,
        encoder: wgpu::CommandEncoder,
        buffers: Vec<(wgpu::Buffer, wgpu::Texture)>,
    ) -> Vec<Arc<ColorImage>> {
        let submission = state.queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        let count = buffers.len();
        for (index, (buffer, texture)) in buffers.into_iter().enumerate() {
            let tx = tx.clone();
            CaptureState::read_texture_rgba_with_viewport(
                &texture,
                buffer,
                vec![egui::ScreenshotCallback::new(move |image| {
                    tx.send((index, image)).unwrap();
                })],
                Some(ViewportId::ROOT),
            );
        }
        state
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(10)),
            })
            .expect("painter readback completes");
        let mut images = vec![None; count];
        for _ in 0..count {
            let (index, image) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            images[index] = Some(image);
        }
        images.into_iter().map(Option::unwrap).collect()
    }

    /// Draw an actual egui texture quad through the same final encode function used
    /// by Painter, then traverse its presentation boundary with an offscreen frame.
    /// Returned images are capture first (if requested), then surface.
    fn draw_frame(painter: &mut Painter, capture: bool, surface: bool) -> Vec<Arc<ColorImage>> {
        draw_frame_with_present(painter, capture, surface, |_| {})
    }

    fn draw_frame_with_present(
        painter: &mut Painter,
        capture: bool,
        surface: bool,
        present: impl FnOnce(wgpu::Texture),
    ) -> Vec<Arc<ColorImage>> {
        let state = painter.render_state().unwrap();
        let size = wgpu::Extent3d {
            width: 5,
            height: 3,
            depth_or_array_layers: 1,
        };
        let id = TextureId::Managed(0);
        state.renderer.write().update_texture(
            &state.device,
            &state.queue,
            id,
            &ImageDelta::full(
                ColorImage::filled([1, 1], Color32::from_rgb(230, 90, 25)),
                TextureOptions::NEAREST,
            ),
        );
        let rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size.width as f32, size.height as f32),
        );
        let mut mesh = epaint::Mesh::with_texture(id);
        mesh.add_rect_with_uv(
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let jobs = [epaint::ClippedPrimitive {
            clip_rect: rect,
            primitive: epaint::Primitive::Mesh(mesh),
        }];
        let screen = renderer::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point: 1.0,
        };
        let target = surface.then(|| CaptureState::new(&state.device, size, state.target_format));
        if painter.options.msaa_samples > 1 {
            let texture = state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("painter proofing MSAA regression"),
                size,
                mip_level_count: 1,
                sample_count: painter.options.msaa_samples,
                dimension: wgpu::TextureDimension::D2,
                format: state.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            painter
                .msaa_texture_view
                .insert(ViewportId::ROOT, texture.create_view(&Default::default()));
        }
        let mut encoder = state.device.create_command_encoder(&Default::default());
        let commands = state.renderer.write().update_buffers(
            &state.device,
            &state.queue,
            &mut encoder,
            &jobs,
            &screen,
        );
        assert!(commands.is_empty());
        let captured = encode_painter_frame(
            &painter.context,
            &mut painter.display_color_passes,
            &mut painter.screen_capture_state,
            &mut encoder,
            PainterFrame {
                viewport: ViewportId::ROOT,
                render_state: &state,
                size,
                format: state.target_format,
                output: target.as_ref().map(|capture| &capture.texture),
                options: painter.options,
                msaa_view: painter.msaa_texture_view.get(&ViewportId::ROOT),
                depth_view: None,
                clear_color: [0.0; 4],
                clipped_primitives: &jobs,
                screen_descriptor: &screen,
                capture,
            },
        );
        let mut buffers: Vec<_> = captured.into_iter().collect();
        if let Some(target) = &target {
            buffers.push((
                CaptureState::copy_texture_to_buffer(&state.device, &target.texture, &mut encoder),
                target.texture.clone(),
            ));
        }
        let images = read_buffers(&state, encoder, buffers);
        let _ = complete_painter_presentation(
            &painter.context,
            ViewportId::ROOT,
            target.map(|target| target.texture),
            present,
            |_| {},
        );
        images
    }

    fn gray_transform() -> crate::DisplayColorTransform {
        crate::DisplayColorTransform {
            m1: [[0.2126, 0.7152, 0.0722]; 3],
            m2: [[0.2126, 0.7152, 0.0722]; 3],
            n: [0.0; 3],
        }
    }

    fn assert_original(image: &ColorImage) {
        assert_eq!(image.resolution(), [5, 3]);
        for pixel in image.pixels() {
            for (actual, expected) in pixel.to_array().into_iter().zip([230_u8, 90, 25, 255]) {
                assert!(actual.abs_diff(expected) <= 1, "original pixel {pixel:?}");
            }
        }
    }

    #[test]
    fn display_color_painter_capture_precedes_transform_and_off_preserves_pixels_with_msaa() {
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
        ] {
            for samples in [1, 4] {
                let mut painter = headless_painter(samples, format);
                let events = Arc::new(Mutex::new(Vec::new()));
                let saved = events.clone();
                let ctx = painter.context.clone();
                crate::install_display_color_observer(
                    &painter.context,
                    Arc::new(move |event| {
                        // A Context read here verifies callback invocation follows lock release.
                        let _ = crate::display_color_transform(&ctx);
                        saved.lock().unwrap().push(event);
                    }),
                );
                // OFF: direct presentation and the original capture+blit path agree.
                let baseline = draw_frame(&mut painter, false, true);
                assert_original(&baseline[0]);
                let off = draw_frame(&mut painter, true, true);
                assert_original(&off[0]);
                assert_eq!(off[0].pixels(), off[1].pixels());
                assert_eq!(off[1].pixels(), baseline[0].pixels());
                painter.screen_capture_state = None;
                crate::set_display_color_transform(&painter.context, Some(gray_transform()));
                let on = draw_frame(&mut painter, true, true);
                assert_original(&on[0]);
                assert_eq!(on[0].pixels(), off[0].pixels());
                for pixel in on[1].pixels() {
                    assert!(
                        pixel.r().abs_diff(pixel.g()) <= 1 && pixel.g().abs_diff(pixel.b()) <= 1
                    );
                    assert_ne!(*pixel, Color32::from_rgb(230, 90, 25));
                    assert_eq!(pixel.a(), 255);
                }
                assert!(
                    painter.screen_capture_state.is_none(),
                    "ON capture uses the proofing intermediate"
                );
                assert_eq!(painter.display_color_passes.len(), 1);
                let encoded = events
                    .lock()
                    .unwrap()
                    .iter()
                    .copied()
                    .find(|event| event.kind == crate::DisplayColorEventKind::Encoded)
                    .expect("color encode event");
                assert!(encoded.cpu_ms >= 0.0 && encoded.cpu_ms.is_finite());
                assert_eq!(
                    (
                        encoded.intermediate_count,
                        encoded.intermediate_bytes,
                        encoded.size_in_pixels
                    ),
                    (1, 60, [5, 3])
                );
                crate::set_display_color_transform(&painter.context, None);
                let restored = draw_frame(&mut painter, false, true);
                assert_eq!(restored[0].pixels(), baseline[0].pixels());
                assert!(painter.display_color_passes.is_empty());
                assert!(
                    events
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|event| event.kind == crate::DisplayColorEventKind::Released
                            && event.intermediate_count == 0
                            && event.intermediate_bytes == 0)
                );
                // Break the test callback's temporary Context -> observer -> Context cycle.
                crate::install_display_color_observer(&painter.context, Arc::new(|_| {}));
            }
        }
    }

    #[test]
    fn display_color_painter_capture_without_surface_does_not_advance_presented_pass() {
        let mut painter = headless_painter(1, wgpu::TextureFormat::Rgba8Unorm);
        let ctx = painter.context.clone();
        let present_calls = std::cell::Cell::new(0);
        for transform in [Some(gray_transform()), None] {
            crate::set_display_color_transform(&ctx, transform);
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
            let before = crate::last_presented_pass(&ctx, ViewportId::ROOT);
            let current = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
            assert_ne!(before, Some(current));
            // The same painter boundary receives Some(offscreen frame), calls present,
            // and publishes this pass only after that callback has returned.
            let shown_images = draw_frame_with_present(&mut painter, true, true, |frame| {
                assert_eq!(frame.size().width, 5);
                assert_eq!(crate::last_presented_pass(&ctx, ViewportId::ROOT), before);
                present_calls.set(present_calls.get() + 1);
            });
            assert_original(&shown_images[0]);
            assert_eq!(
                crate::last_presented_pass(&ctx, ViewportId::ROOT),
                Some(current)
            );
            let shown = crate::last_presented_pass(&ctx, ViewportId::ROOT);
            let calls_before_capture = present_calls.get();
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
            assert_ne!(shown, Some(ctx.cumulative_pass_nr_for(ViewportId::ROOT)));
            // None reaches the identical boundary after encoding and submission, but
            // neither presenting nor publishing a newer pass is permitted.
            let images = draw_frame_with_present(&mut painter, true, false, |_| {
                present_calls.set(present_calls.get() + 1);
                panic!("capture-only work must not call present");
            });
            assert_eq!(images.len(), 1);
            assert_original(&images[0]);
            assert_eq!(present_calls.get(), calls_before_capture);
            assert_eq!(crate::last_presented_pass(&ctx, ViewportId::ROOT), shown);
        }
        assert_eq!(present_calls.get(), 2);
    }

    #[test]
    fn display_color_painter_resources_follow_viewport_resize_removal_gc_and_off() {
        let mut painter = headless_painter(1, wgpu::TextureFormat::Rgba8Unorm);
        let state = painter.render_state().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let saved = events.clone();
        crate::install_display_color_observer(
            &painter.context,
            Arc::new(move |event| saved.lock().unwrap().push(event)),
        );
        let target = ViewportId::from_hash_of("proofing removed viewport");
        let sibling = ViewportId::from_hash_of("proofing retained viewport");
        let size = wgpu::Extent3d {
            width: 2,
            height: 3,
            depth_or_array_layers: 1,
        };
        for unsafe_api in [false, true] {
            for viewport in [ViewportId::ROOT, target, sibling] {
                prepare_display_color_pass(
                    &painter.context,
                    &mut painter.display_color_passes,
                    viewport,
                    &state.device,
                    size,
                    state.target_format,
                )
                .unwrap();
            }
            if unsafe_api {
                // No window handle is attached or borrowed in the None branch.
                unsafe { pollster::block_on(painter.set_window_unsafe(target, None)) }.unwrap();
            } else {
                pollster::block_on(painter.set_window(target, None)).unwrap();
            }
            assert!(!painter.display_color_passes.contains_key(&target));
            assert!(painter.display_color_passes.contains_key(&sibling));
            assert!(painter.display_color_passes.contains_key(&ViewportId::ROOT));
        }
        let bigger = wgpu::Extent3d { width: 4, ..size };
        prepare_display_color_pass(
            &painter.context,
            &mut painter.display_color_passes,
            sibling,
            &state.device,
            bigger,
            state.target_format,
        )
        .unwrap();
        assert_eq!(
            painter.display_color_passes[&sibling].texture().size(),
            bigger
        );
        let last = *events.lock().unwrap().last().unwrap();
        assert_eq!((last.intermediate_count, last.intermediate_bytes), (2, 72));
        let mut active = ViewportIdSet::default();
        active.insert(sibling);
        painter.gc_viewports(&active);
        assert_eq!(painter.display_color_passes.len(), 1);
        assert_eq!(
            events.lock().unwrap().last().unwrap().intermediate_bytes,
            48
        );
        // OFF retires all intermediates even when no surface/paint can be acquired.
        crate::set_display_color_transform(&painter.context, None);
        painter.paint_and_update_textures_impl(
            sibling,
            1.0,
            [0.0; 4],
            &[],
            &mut Default::default(),
            vec![],
            None,
            None,
        );
        assert!(painter.display_color_passes.is_empty());
        let final_event = *events.lock().unwrap().last().unwrap();
        assert_eq!(final_event.kind, crate::DisplayColorEventKind::Released);
        assert_eq!(
            (
                final_event.intermediate_count,
                final_event.intermediate_bytes
            ),
            (0, 0)
        );
    }
}

/// Diagnostic classification only; resource completion belongs exclusively to TextureDelivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintOutcome {
    RenderStateAbsent,
    AppliedWithoutPaint,
    SurfaceAbsent,
    SurfaceRecreated,
    SurfaceRecreationFailed,
    SurfaceReconfigured,
    Skipped,
    CaptureZeroSized,
    CaptureOnly,
    Submitted,
}

impl PaintOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::RenderStateAbsent => "RenderStateAbsent",
            Self::AppliedWithoutPaint => "AppliedWithoutPaint",
            Self::SurfaceAbsent => "SurfaceAbsent",
            Self::SurfaceRecreated => "SurfaceRecreated",
            Self::SurfaceRecreationFailed => "SurfaceRecreationFailed",
            Self::SurfaceReconfigured => "SurfaceReconfigured",
            Self::Skipped => "Skipped",
            Self::CaptureZeroSized => "CaptureZeroSized",
            Self::CaptureOnly => "CaptureOnly",
            Self::Submitted => "Submitted",
        }
    }
}

/// Keep only a printable summary across draining. It carries no texture application rights.
/// Constructed before TextureDelivery so its drop observes that owner's completed submission/free.
struct DeliveryProbe {
    site: &'static str,
    viewport_id: ViewportId,
    capture: bool,
    atlas: SafeText,
    outcome: PaintOutcome,
}

impl DeliveryProbe {
    fn new(
        site: &'static str,
        viewport_id: ViewportId,
        capture: bool,
        textures_delta: &epaint::textures::TexturesDelta,
        outcome: PaintOutcome,
    ) -> Self {
        let mut atlas = safe_format!("");
        for delta in textures_delta
            .set
            .get(&epaint::TextureId::default())
            .into_iter()
            .flatten()
        {
            if !atlas.as_str().is_empty() {
                atlas.push(&safe_format!(","));
            }
            atlas.push(&safe_format!(
                "{}x{}{}",
                delta.image.width(),
                delta.image.height(),
                if delta.pos.is_none() {
                    "full"
                } else {
                    "partial"
                },
            ));
        }
        Self {
            site,
            viewport_id,
            capture,
            atlas,
            outcome,
        }
    }
}

impl Drop for DeliveryProbe {
    fn drop(&mut self) {
        if !self.atlas.as_str().is_empty() {
            crate::atlas_diag::log_line(safe_format!(
                "[atlas-probe] site={} outcome={} deltas=[{}]",
                self.site,
                self.outcome.as_str(),
                self.atlas
            ));
        }
        if self.capture && crate::atlas_diag::capture_probe_active() {
            crate::atlas_diag::log_line(safe_format!(
                "[capture-probe] wgpu_capture_outcome viewport={} outcome={}",
                crate::atlas_diag::viewport_number(self.viewport_id),
                self.outcome.as_str()
            ));
        }
    }
}

/// The size a window's surface should have: the area egui lays out over.
///
/// That is [`winit::window::Window::inner_size`], except on iOS where it is
/// [`winit::window::Window::outer_size`]: there `inner_size` is only the safe area, while
/// `egui_winit::screen_size_in_pixels` lays egui out over the whole screen. A surface sized
/// to the safe area would be stretched over the screen by the OS.
pub fn surface_size(window: &winit::window::Window) -> winit::dpi::PhysicalSize<u32> {
    if cfg!(target_os = "ios") {
        window.outer_size()
    } else {
        window.inner_size()
    }
}
