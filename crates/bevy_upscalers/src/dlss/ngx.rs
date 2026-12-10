//! NGX, initialised for a device.

use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
use std::ops::{Deref, DerefMut};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, MutexGuard};

use bevy::log::debug;

use super::ffi::{self, Parameter, WideChar};
use super::{params, vulkan};
use crate::{DlssSettings, FrameGenError};

/// What NGX is told about the application, and keeps pointers to.
pub(super) struct AppInfo {
    project_id: CString,
    engine_version: CString,
    data_path: Vec<WideChar>,
    /// Where NGX is told to look for libraries, besides its own places.
    libraries: Vec<std::path::PathBuf>,
    _paths: Vec<Vec<WideChar>>,
    path_pointers: Vec<*const WideChar>,
}

// SAFETY: the pointers are into `_paths`, which moves with them and is never changed.
unsafe impl Send for AppInfo {}
// SAFETY: as above; nothing is mutated.
unsafe impl Sync for AppInfo {}

impl AppInfo {
    pub fn new(settings: &DlssSettings) -> Result<Self, FrameGenError> {
        if !is_uuid(&settings.project_id) {
            return Err(FrameGenError::DlssProjectId(settings.project_id.clone()));
        }
        let mut libraries = settings.library_paths.clone();
        libraries.extend(super::libraries::of_cargo());
        let paths: Vec<_> = libraries.iter().map(|p| wide(p.as_os_str())).collect();
        let data_path = settings
            .data_path
            .clone()
            .unwrap_or_else(std::env::temp_dir);
        Ok(Self {
            project_id: CString::new(settings.project_id.as_str()).expect("a UUID has no NUL"),
            engine_version: CString::new(env!("CARGO_PKG_VERSION")).expect("a version has no NUL"),
            data_path: wide(data_path.as_os_str()),
            path_pointers: paths.iter().map(Vec::as_ptr).collect(),
            _paths: paths,
            libraries,
        })
    }

    /// Whether the application brings `library`: next to the executable or
    /// in one of the directories NGX is told of. NVIDIA's driver may bring a
    /// copy of its own, which only NGX knows about.
    fn brings(&self, library: &str) -> bool {
        let executable = std::env::current_exe().ok();
        let beside = executable.as_deref().and_then(std::path::Path::parent);
        super::libraries::present(
            library,
            beside
                .into_iter()
                .chain(self.libraries.iter().map(std::path::PathBuf::as_path)),
        )
    }

    pub fn project_id(&self) -> *const c_char {
        self.project_id.as_ptr()
    }

    pub fn engine_version(&self) -> *const c_char {
        self.engine_version.as_ptr()
    }

    pub fn data_path(&self) -> *const WideChar {
        self.data_path.as_ptr()
    }

    /// Points into `self`.
    pub fn common(&self) -> ffi::FeatureCommonInfo {
        ffi::FeatureCommonInfo {
            path_list: ffi::PathListInfo {
                path: self.path_pointers.as_ptr(),
                length: self.path_pointers.len() as u32,
            },
            internal: null_mut(),
            logging: ffi::LoggingInfo {
                callback: Some(log),
                minimum_level: 1,
                disable_other_sinks: true,
            },
        }
    }

    /// Points into `self` and `common`.
    pub fn discovery(
        &self,
        common: &ffi::FeatureCommonInfo,
        feature: c_int,
    ) -> ffi::FeatureDiscoveryInfo {
        ffi::FeatureDiscoveryInfo {
            sdk_version: ffi::VERSION_API,
            feature,
            identifier: ffi::ApplicationIdentifier {
                kind: ffi::IDENTIFIER_PROJECT_ID,
                value: ffi::IdentifierValue {
                    project: ffi::ProjectIdDescription {
                        project_id: self.project_id(),
                        engine_type: ffi::ENGINE_TYPE_CUSTOM,
                        engine_version: self.engine_version(),
                    },
                },
            },
            data_path: self.data_path(),
            common,
        }
    }
}

/// `8-4-4-4-12` hexadecimal digits: NGX takes nothing else.
fn is_uuid(id: &str) -> bool {
    let groups: Vec<_> = id.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|group| group.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// What NGX has to say ends up in the app's log, at debug level.
unsafe extern "C" fn log(message: *const c_char, _level: c_int, _component: c_int) {
    if message.is_null() {
        return;
    }
    // SAFETY: NGX passes a NUL-terminated string that lives as long as the call.
    let message = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    debug!(target: "bevy_upscalers::ngx", "{}", message.trim_end());
}

#[cfg(windows)]
fn wide(s: &OsStr) -> Vec<WideChar> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}

#[cfg(not(windows))]
fn wide(s: &OsStr) -> Vec<WideChar> {
    s.to_string_lossy()
        .chars()
        .map(|c| c as WideChar)
        .chain([0])
        .collect()
}

/// The error of an NGX call.
pub(super) fn check(what: &'static str, result: ffi::NgxResult) -> Result<(), FrameGenError> {
    if result == ffi::SUCCESS {
        Ok(())
    } else {
        Err(FrameGenError::Dlss {
            what,
            code: result,
            reason: reason(result),
        })
    }
}

fn reason(code: ffi::NgxResult) -> &'static str {
    match code.wrapping_sub(0xBAD0_0000) {
        0 => "failed",
        1 => "not supported by this system, GPU or graphics API",
        2 => "an error of the graphics API, the driver or the system",
        3 => "the feature exists already",
        4 => "the feature was not found",
        5 => "invalid parameter",
        6 => "the scratch buffer is too small",
        7 => "NGX is not initialised",
        8 => "an input has an unsupported format",
        9 => "an output is not writable",
        10 => "an input is missing",
        11 => "the feature could not be initialised, its library is probably missing",
        12 => "the driver or the feature's library is out of date",
        13 => "out of video memory",
        14 => "unsupported format",
        15 => "the data path is not writable",
        16 => "unsupported parameter",
        17 => "NVIDIA restricts the feature for this application",
        18 => "not implemented by this driver or library",
        _ => "unknown error",
    }
}

/// A set of named parameters.
pub(super) struct Parameters(*mut Parameter);

impl Parameters {
    pub fn set_u32(&mut self, name: &CStr, value: u32) {
        // SAFETY: a live parameter map and a NUL-terminated name; the same below.
        unsafe { ffi::NVSDK_NGX_Parameter_SetUI(self.0, name.as_ptr(), value) }
    }

    pub fn set_i32(&mut self, name: &CStr, value: i32) {
        // SAFETY: see `set_u32`.
        unsafe { ffi::NVSDK_NGX_Parameter_SetI(self.0, name.as_ptr(), value) }
    }

    pub fn set_u64(&mut self, name: &CStr, value: u64) {
        // SAFETY: see `set_u32`.
        unsafe { ffi::NVSDK_NGX_Parameter_SetULL(self.0, name.as_ptr(), value) }
    }

    pub fn set_f32(&mut self, name: &CStr, value: f32) {
        // SAFETY: see `set_u32`.
        unsafe { ffi::NVSDK_NGX_Parameter_SetF(self.0, name.as_ptr(), value) }
    }

    /// `value` has to live until whatever reads the parameter has been called.
    pub fn set_pointer(&mut self, name: &CStr, value: *const c_void) {
        // SAFETY: see `set_u32`.
        unsafe {
            ffi::NVSDK_NGX_Parameter_SetVoidPointer(self.0, name.as_ptr(), value.cast_mut());
        }
    }

    pub fn get_i32(&self, name: &CStr) -> Option<i32> {
        let mut value = 0;
        // SAFETY: see `set_u32`.
        let result = unsafe { ffi::NVSDK_NGX_Parameter_GetI(self.0, name.as_ptr(), &mut value) };
        (result == ffi::SUCCESS).then_some(value)
    }

    pub fn get_u32(&self, name: &CStr) -> Option<u32> {
        let mut value = 0;
        // SAFETY: see `set_u32`.
        let result = unsafe { ffi::NVSDK_NGX_Parameter_GetUI(self.0, name.as_ptr(), &mut value) };
        (result == ffi::SUCCESS).then_some(value)
    }

    pub fn get_u64(&self, name: &CStr) -> Option<u64> {
        let mut value = 0;
        // SAFETY: see `set_u32`.
        let result = unsafe { ffi::NVSDK_NGX_Parameter_GetULL(self.0, name.as_ptr(), &mut value) };
        (result == ffi::SUCCESS).then_some(value)
    }

    pub fn get_pointer(&self, name: &CStr) -> Option<*mut c_void> {
        let mut value = null_mut();
        // SAFETY: see `set_u32`.
        let result =
            unsafe { ffi::NVSDK_NGX_Parameter_GetVoidPointer(self.0, name.as_ptr(), &mut value) };
        (result == ffi::SUCCESS && !value.is_null()).then_some(value)
    }

    pub fn raw(&self) -> *mut Parameter {
        self.0
    }
}

/// The graphics API NGX was initialised for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Api {
    Vulkan,
    #[cfg(windows)]
    Dx12,
}

/// NGX for a device. Shut down when the last feature made with it is gone.
pub(crate) struct Ngx {
    state: Mutex<State>,
    api: Api,
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter: wgpu::Adapter,
    _app: AppInfo,
}

/// NGX's answer on Ray Reconstruction, with the commonest reason for a no
/// put plainly: its library is one more file, and without it NGX only says
/// that the feature is missing. A yes stands whatever the application brings,
/// since the driver may have a copy of its own.
fn ray_reconstruction_answer(
    answer: Result<(), FrameGenError>,
    library_present: impl FnOnce() -> bool,
) -> Result<(), FrameGenError> {
    match answer {
        Err(_) if !library_present() => Err(FrameGenError::DlssUnavailable(format!(
            "runtime not found: {}",
            super::libraries::RAY_RECONSTRUCTION
        ))),
        answer => answer,
    }
}

/// NGX is not thread safe, and there is one for the process: every call into it holds this.
static NGX: Mutex<()> = Mutex::new(());

pub(super) fn lock_ngx() -> MutexGuard<'static, ()> {
    NGX.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state of an [`Ngx`], with NGX locked.
struct Locked<'a> {
    state: MutexGuard<'a, State>,
    _ngx: MutexGuard<'static, ()>,
}

impl Deref for Locked<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.state
    }
}

impl DerefMut for Locked<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

struct State {
    capabilities: Parameters,
    #[cfg(windows)]
    lists: Option<super::dx12::CommandLists>,
}

// SAFETY: the raw pointers are NGX's, which does not care for the thread as long as calls do not
// overlap; they do not, behind the mutex.
unsafe impl Send for State {}

impl State {
    /// The video memory DLSS holds, as `NGX_DLSS_GET_STATS` answers it: all features, and
    /// what NGX keeps cached of released ones. `None` where the library has no answer.
    fn video_memory(&mut self) -> Option<u64> {
        let callback = self.capabilities.get_pointer(params::GET_STATS_CALLBACK)?;
        // SAFETY: NGX documents the parameter as a pointer to a function of this type, to be
        // called with the capability parameters (`NGX_DLSS_GET_STATS_2`).
        let result = unsafe {
            let callback: ffi::GetStatsCallback = std::mem::transmute(callback);
            callback(self.capabilities.raw())
        };
        if result != ffi::SUCCESS {
            return None;
        }
        self.capabilities.get_u64(params::SIZE_IN_BYTES)
    }

    /// Logs [`Self::video_memory`] at debug level, after `event` (`"created"`, `"released"`).
    fn log_video_memory(&mut self, what: &str, event: &str) {
        if !bevy::log::tracing::enabled!(bevy::log::Level::DEBUG) {
            return;
        }
        match self.video_memory() {
            Some(bytes) => debug!(
                "NGX video memory after {what} was {event}: {:.1} MiB ({bytes} bytes)",
                bytes as f64 / (1024.0 * 1024.0)
            ),
            None => debug!("NGX video memory after {what} was {event}: no answer"),
        }
    }
}

impl Ngx {
    /// `vulkan` says whether the extensions DLSS needs were enabled; DirectX 12 has none.
    pub fn new(
        settings: &DlssSettings,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vulkan_extensions: bool,
    ) -> Result<Arc<Self>, FrameGenError> {
        let info = adapter.get_info();
        if !super::is_nvidia(info.vendor) {
            return Err(FrameGenError::DlssUnavailable(format!(
                "{} is not an NVIDIA GPU",
                info.name
            )));
        }
        let app = AppInfo::new(settings)?;
        let _ngx = lock_ngx();
        let api = match info.backend {
            wgpu::Backend::Vulkan if vulkan_extensions => {
                vulkan::init(&app, device)?;
                Api::Vulkan
            }
            wgpu::Backend::Vulkan => {
                return Err(FrameGenError::DlssUnavailable(
                    "the Vulkan device was created without the extensions DLSS needs (is \
                     FrameGenPlugin added before DefaultPlugins?)"
                        .into(),
                ));
            }
            #[cfg(windows)]
            wgpu::Backend::Dx12 => {
                super::dx12::init(&app, device)?;
                Api::Dx12
            }
            backend => {
                return Err(FrameGenError::DlssUnavailable(format!(
                    "DLSS does not run on {backend}"
                )));
            }
        };
        let mut raw = null_mut();
        // SAFETY: NGX was initialised above.
        let result = unsafe {
            match api {
                Api::Vulkan => ffi::NVSDK_NGX_VULKAN_GetCapabilityParameters(&mut raw),
                #[cfg(windows)]
                Api::Dx12 => ffi::NVSDK_NGX_D3D12_GetCapabilityParameters(&mut raw),
            }
        };
        if let Err(error) = check("querying capabilities", result) {
            shut_down(api, device);
            return Err(error);
        }
        let mut capabilities = Parameters(raw);
        // Released features give their video memory back, instead of NGX keeping it for the next
        // one until it is shut down: every change of quality, size or Ray Reconstruction makes a
        // new feature, and the cache grew by gigabytes while settings were browsed. Each feature's
        // parameters say so too, before it is released (`Feature::drop`).
        capabilities.set_i32(params::FREE_MEM_ON_RELEASE, 1);
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                capabilities,
                #[cfg(windows)]
                lists: None,
            }),
            api,
            device: device.clone(),
            queue: queue.clone(),
            adapter: adapter.clone(),
            _app: app,
        }))
    }

    /// Whether features execute their work instead of returning commands.
    pub fn executes(&self) -> bool {
        self.api != Api::Vulkan
    }

    /// Whether DLSS Super Resolution runs; if not, why.
    pub fn super_resolution(&self) -> Result<(), FrameGenError> {
        self.available(
            params::SUPER_SAMPLING_AVAILABLE,
            params::SUPER_SAMPLING_INIT_RESULT,
            "DLSS Super Resolution",
        )
    }

    /// Whether DLSS Ray Reconstruction runs; if not, why.
    pub fn ray_reconstruction(&self) -> Result<(), FrameGenError> {
        let answer = self.available(
            params::RR_AVAILABLE,
            params::RR_INIT_RESULT,
            "DLSS Ray Reconstruction",
        );
        ray_reconstruction_answer(answer, || {
            self._app.brings(super::libraries::RAY_RECONSTRUCTION)
        })
    }

    /// How many frames DLSS Frame Generation puts between two; if none, why.
    pub fn generated_frames(&self) -> Result<u32, FrameGenError> {
        self.available(
            params::FG_AVAILABLE,
            params::FG_INIT_RESULT,
            "DLSS Frame Generation",
        )?;
        let max = self
            .lock()
            .capabilities
            .get_u32(params::FG_MULTI_FRAME_COUNT_MAX);
        Ok(max.unwrap_or(1).max(1))
    }

    fn available(
        &self,
        available: &CStr,
        init_result: &CStr,
        what: &'static str,
    ) -> Result<(), FrameGenError> {
        let state = self.lock();
        if state.capabilities.get_i32(available).unwrap_or(0) != 0 {
            return Ok(());
        }
        // An absent result is a library that was not found.
        let code = state.capabilities.get_i32(init_result);
        check(what, code.map_or(0xBAD0_000B, |code| code as u32))?;
        Err(FrameGenError::DlssUnavailable(format!(
            "{what} is not available"
        )))
    }

    fn lock(&self) -> Locked<'_> {
        Locked {
            _ngx: lock_ngx(),
            state: self.state.lock().unwrap_or_else(|e| e.into_inner()),
        }
    }

    /// The video memory DLSS holds, cache included (`NGX_DLSS_GET_STATS`).
    #[cfg(test)]
    pub(super) fn video_memory(&self) -> Option<u64> {
        self.lock().video_memory()
    }

    /// Whether released features give their video memory back.
    #[cfg(test)]
    pub(super) fn frees_memory_on_release(&self) -> bool {
        self.lock()
            .capabilities
            .get_i32(params::FREE_MEM_ON_RELEASE)
            == Some(1)
    }

    /// The resolution to render at for `output`, as the DLSS library wants it for a quality.
    pub fn optimal_render_size(
        &self,
        output: [u32; 2],
        perf_quality: i32,
    ) -> Result<[u32; 2], FrameGenError> {
        self.optimal_render_size_of(params::OPTIMAL_SETTINGS_CALLBACK, output, perf_quality)
    }

    /// The same for the feature whose library answers through `callback`: Ray Reconstruction has
    /// its own.
    pub(super) fn optimal_render_size_of(
        &self,
        callback: &CStr,
        output: [u32; 2],
        perf_quality: i32,
    ) -> Result<[u32; 2], FrameGenError> {
        let mut state = self.lock();
        let parameters = &mut state.capabilities;
        let callback = parameters
            .get_pointer(callback)
            .ok_or_else(|| FrameGenError::DlssUnavailable("DLSS is out of date".into()))?;
        parameters.set_u32(params::WIDTH, output[0]);
        parameters.set_u32(params::HEIGHT, output[1]);
        parameters.set_i32(params::PERF_QUALITY, perf_quality);
        // Some older libraries expect it.
        parameters.set_i32(params::RTX_VALUE, 0);
        // SAFETY: NGX documents the parameter as a pointer to a function of this type.
        let result = unsafe {
            let callback: ffi::OptimalSettingsCallback = std::mem::transmute(callback);
            callback(parameters.raw())
        };
        check("querying the render resolution", result)?;
        let size = [params::OUT_WIDTH, params::OUT_HEIGHT]
            .map(|name| parameters.get_u32(name).unwrap_or(0));
        // Zero for a quality the library does not offer.
        if size.contains(&0) {
            Err(FrameGenError::DlssUnavailable(
                "DLSS does not offer this quality".into(),
            ))
        } else {
            Ok(size)
        }
    }
}

impl Drop for Ngx {
    fn drop(&mut self) {
        let done = crate::gpu_wait::wait_for_gpu(&self.device, "shutting NGX down");
        let _ngx = lock_ngx();
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        #[cfg(windows)]
        let done = done && state.lists.as_mut().is_none_or(|lists| lists.wait());
        if !done {
            // NGX may still be at work on the GPU: it stays, rather than the device lost.
            #[cfg(windows)]
            std::mem::forget(state.lists.take());
            return;
        }
        // SAFETY: initialised in `new`, and every feature holds an `Arc` of this.
        unsafe {
            match self.api {
                Api::Vulkan => ffi::NVSDK_NGX_VULKAN_DestroyParameters(state.capabilities.0),
                #[cfg(windows)]
                Api::Dx12 => ffi::NVSDK_NGX_D3D12_DestroyParameters(state.capabilities.0),
            };
        }
        shut_down(self.api, &self.device);
    }
}

fn shut_down(api: Api, device: &wgpu::Device) {
    match api {
        Api::Vulkan => vulkan::shut_down(device),
        #[cfg(windows)]
        Api::Dx12 => super::dx12::shut_down(device),
    }
}

/// What a feature reads or writes: a texture under a parameter's name.
pub(super) struct Binding<'a> {
    pub name: &'static CStr,
    pub texture: Option<&'a wgpu::Texture>,
    pub writable: bool,
}

impl<'a> Binding<'a> {
    pub fn input(name: &'static CStr, texture: &'a wgpu::Texture) -> Self {
        Self {
            name,
            texture: Some(texture),
            writable: false,
        }
    }

    pub fn optional(name: &'static CStr, texture: Option<&'a wgpu::Texture>) -> Self {
        Self {
            name,
            texture,
            writable: false,
        }
    }

    pub fn output(name: &'static CStr, texture: &'a wgpu::Texture) -> Self {
        Self {
            name,
            texture: Some(texture),
            writable: true,
        }
    }
}

/// An output, and what is set for it.
pub(super) type Evaluation<'a> = (Binding<'a>, Box<dyn Fn(&mut Parameters) + 'a>);

/// An instance of a DLSS feature, with its history.
pub(super) struct Feature {
    ngx: Arc<Ngx>,
    /// What it is, for the log.
    what: &'static str,
    handle: *mut ffi::Handle,
    parameters: Parameters,
}

// SAFETY: see `State`; the handle and the parameters are only used under its mutex.
unsafe impl Send for Feature {}
// SAFETY: through a shared reference only the `Arc` is reachable; the pointers need `&mut`.
unsafe impl Sync for Feature {}

impl Feature {
    pub fn new(
        ngx: &Arc<Ngx>,
        what: &'static str,
        feature: c_int,
        set: impl FnOnce(&mut Parameters),
    ) -> Result<Self, FrameGenError> {
        let allocated = ngx.lock();
        let mut raw = null_mut();
        // SAFETY: NGX is initialised for this API.
        let result = unsafe {
            match ngx.api {
                Api::Vulkan => ffi::NVSDK_NGX_VULKAN_AllocateParameters(&mut raw),
                #[cfg(windows)]
                Api::Dx12 => ffi::NVSDK_NGX_D3D12_AllocateParameters(&mut raw),
            }
        };
        drop(allocated);
        check(what, result)?;
        // Owns the parameters from here on. Locks NGX when it is dropped, so it has to outlive the
        // lock below, also if something panics.
        let mut this = Self {
            ngx: ngx.clone(),
            what,
            handle: null_mut(),
            parameters: Parameters(raw),
        };
        let mut state = ngx.lock();
        this.parameters.set_u32(params::CREATION_NODE_MASK, 1);
        this.parameters.set_u32(params::VISIBILITY_NODE_MASK, 1);
        set(&mut this.parameters);
        let (parameters, handle) = (this.parameters.raw(), &mut this.handle);
        let result = match ngx.api {
            Api::Vulkan => vulkan::record(&ngx.device, what, |device, commands| {
                // SAFETY: a command buffer that is being recorded, of the device NGX has.
                unsafe {
                    ffi::NVSDK_NGX_VULKAN_CreateFeature1(
                        device, commands, feature, parameters, handle,
                    )
                }
            })
            .map(|commands| {
                ngx.queue.submit([commands]);
            }),
            #[cfg(windows)]
            Api::Dx12 => {
                super::dx12::execute(&mut state.lists, &ngx.device, what, Vec::new(), |list| {
                    // SAFETY: an open command list of the device NGX has.
                    unsafe { ffi::NVSDK_NGX_D3D12_CreateFeature(list, feature, parameters, handle) }
                })
            }
        };
        if result.is_ok() {
            state.log_video_memory(what, "created");
        }
        drop(state);
        result.map(|()| this)
    }

    /// Runs the feature once for every entry of `evaluations`, which sets what differs.
    ///
    /// On Vulkan, returns commands to submit after everything recorded so far. On DirectX 12 it is
    /// executed right here: everything before has to be submitted already.
    pub fn evaluate(
        &mut self,
        what: &'static str,
        bindings: &[Binding],
        set: impl FnOnce(&mut Parameters),
        evaluations: Vec<Evaluation>,
    ) -> Result<Option<wgpu::CommandBuffer>, FrameGenError> {
        let Self {
            ngx,
            handle,
            parameters,
            ..
        } = self;
        #[cfg_attr(not(windows), expect(unused_mut, unused_variables))]
        let mut state = ngx.lock();
        set(parameters);
        let handle = *handle;
        // What the GPU uses through NGX, which wgpu knows nothing of.
        let textures: Vec<wgpu::Texture> = bindings
            .iter()
            .chain(evaluations.iter().map(|(output, _)| output))
            .filter_map(|binding| binding.texture.cloned())
            .collect();
        match ngx.api {
            Api::Vulkan => {
                let mut views = Vec::new();
                // Boxed, so that pointers to them survive the vector growing.
                let mut resources: Vec<Box<ffi::ResourceVk>> = Vec::new();
                let mut describe = |binding: &Binding| -> *const ffi::ResourceVk {
                    let Some(texture) = binding.texture else {
                        return null();
                    };
                    let (view, resource) =
                        vulkan::resource(&ngx.adapter, texture, binding.writable);
                    views.push(view);
                    let resource = Box::new(resource);
                    let pointer: *const ffi::ResourceVk = &*resource;
                    resources.push(resource);
                    pointer
                };
                for binding in bindings {
                    let resource = describe(binding);
                    parameters.set_pointer(binding.name, resource.cast());
                }
                // Before recording: that holds a lock, and so does looking into a texture.
                let outputs: Vec<_> = evaluations
                    .iter()
                    .map(|(output, _)| describe(output))
                    .collect();
                let commands = vulkan::record(&ngx.device, what, |_, commands| {
                    for ((output, set), resource) in evaluations.iter().zip(&outputs) {
                        parameters.set_pointer(output.name, resource.cast());
                        set(parameters);
                        // SAFETY: a live feature, a command buffer that is being recorded, and
                        // everything the parameters point to lives until after the loop.
                        let result = unsafe {
                            ffi::NVSDK_NGX_VULKAN_EvaluateFeature_C(
                                commands,
                                handle,
                                parameters.raw(),
                                null_mut(),
                            )
                        };
                        if result != ffi::SUCCESS {
                            return result;
                        }
                    }
                    ffi::SUCCESS
                });
                drop(resources);
                let commands = commands?;
                vulkan::keep_until_done(&commands, (views, textures));
                Ok(Some(commands))
            }
            #[cfg(windows)]
            Api::Dx12 => {
                for binding in bindings {
                    super::dx12::bind(parameters, binding);
                }
                super::dx12::execute(&mut state.lists, &ngx.device, what, textures, |list| {
                    for (output, set) in &evaluations {
                        super::dx12::bind(parameters, output);
                        set(parameters);
                        // SAFETY: a live feature and an open command list.
                        let result = unsafe {
                            ffi::NVSDK_NGX_D3D12_EvaluateFeature_C(
                                list,
                                handle,
                                parameters.raw(),
                                null_mut(),
                            )
                        };
                        if result != ffi::SUCCESS {
                            return result;
                        }
                    }
                    ffi::SUCCESS
                })
                .map(|()| None)
            }
        }
    }

    /// Whether [`Self::evaluate`] executes instead of returning commands.
    pub fn executes(&self) -> bool {
        self.ngx.executes()
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.ngx.device
    }
}

impl Drop for Feature {
    fn drop(&mut self) {
        // NGX wants nothing of it in flight.
        let done = crate::gpu_wait::wait_for_gpu(&self.ngx.device, self.what);
        let mut state = self.ngx.lock();
        #[cfg(windows)]
        let done = done && state.lists.as_mut().is_none_or(|lists| lists.wait());
        if !done {
            // The GPU may still run it: it stays, with its memory and NGX, rather than the device
            // lost.
            drop(state);
            std::mem::forget(self.ngx.clone());
            return;
        }
        // Its video memory goes with it, not into NGX's cache (see `Ngx::new`).
        self.parameters.set_i32(params::FREE_MEM_ON_RELEASE, 1);
        // SAFETY: created in `new` for this API; the handle is null if that failed half-way.
        unsafe {
            match self.ngx.api {
                Api::Vulkan => {
                    if !self.handle.is_null() {
                        ffi::NVSDK_NGX_VULKAN_ReleaseFeature(self.handle);
                    }
                    ffi::NVSDK_NGX_VULKAN_DestroyParameters(self.parameters.0);
                }
                #[cfg(windows)]
                Api::Dx12 => {
                    if !self.handle.is_null() {
                        ffi::NVSDK_NGX_D3D12_ReleaseFeature(self.handle);
                    }
                    ffi::NVSDK_NGX_D3D12_DestroyParameters(self.parameters.0);
                }
            }
        }
        if !self.handle.is_null() {
            state.log_video_memory(self.what, "released");
        }
    }
}

/// Puts textures into the states NGX expects: inputs readable, outputs writable, by shaders.
pub(super) fn transition<'a>(
    encoder: &mut wgpu::CommandEncoder,
    inputs: impl IntoIterator<Item = &'a wgpu::Texture>,
    outputs: impl IntoIterator<Item = &'a wgpu::Texture>,
) {
    let to = |state| {
        move |texture: &'a wgpu::Texture| wgpu::TextureTransition {
            texture,
            selector: None,
            state,
        }
    };
    let transitions: Vec<_> = inputs
        .into_iter()
        .map(to(wgpu::TextureUses::RESOURCE))
        .chain(
            outputs
                .into_iter()
                .map(to(wgpu::TextureUses::STORAGE_READ_WRITE)),
        )
        .collect();
    encoder.transition_resources(std::iter::empty(), transitions.into_iter());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_ids() {
        assert!(is_uuid("5f0c1e0a-6c3d-4b0e-9a57-3f6f0c1b2d4e"));
        assert!(!is_uuid(""));
        assert!(!is_uuid("5f0c1e0a6c3d4b0e9a573f6f0c1b2d4e"));
        assert!(!is_uuid("5f0c1e0a-6c3d-4b0e-9a57-3f6f0c1b2d4g"));
        let settings = DlssSettings::new("my game");
        assert!(matches!(
            AppInfo::new(&settings),
            Err(FrameGenError::DlssProjectId(_))
        ));
    }

    #[test]
    fn a_missing_ray_reconstruction_library_is_named() {
        let no = || {
            Err(FrameGenError::DlssUnavailable(
                "DLSS Ray Reconstruction is not available".into(),
            ))
        };
        // NGX says no and the file is not there: that is the reason.
        let reason = ray_reconstruction_answer(no(), || false).unwrap_err();
        assert_eq!(
            reason.to_string(),
            format!(
                "runtime not found: {}",
                crate::dlss::libraries::RAY_RECONSTRUCTION
            )
        );
        // The file is there: NGX's own reason stands.
        let reason = ray_reconstruction_answer(no(), || true).unwrap_err();
        assert_eq!(
            reason.to_string(),
            "DLSS Ray Reconstruction is not available"
        );
        // NGX says yes (the driver's copy): nobody looks for the file.
        ray_reconstruction_answer(Ok(()), || panic!("not asked")).unwrap();
    }

    #[test]
    fn paths_end_in_nul_and_survive_a_move() {
        let mut settings = DlssSettings::new("5f0c1e0a-6c3d-4b0e-9a57-3f6f0c1b2d4e");
        settings.library_paths = vec!["first".into(), "sécond".into()];
        let app = Box::new(AppInfo::new(&settings).unwrap());
        let common = app.common();
        assert!(common.path_list.length >= 2);
        // SAFETY: `length` pointers to NUL-terminated strings, alive in `app`.
        unsafe {
            let second = *common.path_list.path.add(1);
            let length = (0..).take_while(|n| *second.add(*n) != 0).count();
            assert_eq!(length, "sécond".chars().count());
        }
    }

    #[test]
    fn errors_have_reasons() {
        assert!(check("", ffi::SUCCESS).is_ok());
        let error = check("creating", 0xBAD0_000C).unwrap_err().to_string();
        assert!(error.contains("out of date"), "{error}");
        assert!(check("creating", 7).is_err());
    }
}
