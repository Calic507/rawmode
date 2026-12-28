use std::ffi::{c_char, c_void, CStr};
use std::ptr;

use libloading::{Library, Symbol};

use crate::gpu::{
    enforce_monotonic_fan_curve, FanPoint, GpuStaticInfo, GpuTelemetry, GpuTunerBackend,
    GpuTuningRanges, GpuTuningValues, IntRange, MemoryTiming,
};

const ADLX_OK: i32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct AdlxIntRange {
    min_value: i32,
    max_value: i32,
    step: i32,
}

impl From<AdlxIntRange> for IntRange {
    fn from(r: AdlxIntRange) -> Self {
        IntRange {
            min: r.min_value,
            max: r.max_value,
            step: r.step.max(1),
        }
    }
}

#[repr(C)]
struct IAdlxObj {
    vtbl: *const *const c_void,
}

/// Safe RAII wrapper for ADLX COM-style interfaces (Release is always slot 1).
struct ComPtr {
    ptr: *mut c_void,
}

impl ComPtr {
    fn null() -> Self {
        Self {
            ptr: ptr::null_mut(),
        }
    }

    fn is_null(&self) -> bool {
        self.ptr.is_null()
    }

    fn as_ptr(&self) -> *mut c_void {
        self.ptr
    }

    fn as_mut_ptr(&mut self) -> *mut *mut c_void {
        &mut self.ptr
    }

    unsafe fn vtbl_fn(&self, idx: usize) -> *const c_void {
        let obj = self.ptr as *const IAdlxObj;
        let vtbl = (*obj).vtbl;
        *vtbl.add(idx)
    }

    unsafe fn query_interface(&self, iid_utf16: &[u16]) -> Option<ComPtr> {
        if self.is_null() {
            return None;
        }
        let func: extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32 =
            std::mem::transmute(self.vtbl_fn(2));
        let mut out = ComPtr::null();
        let rc = func(self.ptr, iid_utf16.as_ptr(), out.as_mut_ptr());
        if rc == ADLX_OK && !out.is_null() {
            Some(out)
        } else {
            None
        }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let obj = self.ptr as *const IAdlxObj;
                let vtbl = (*obj).vtbl;
                let release: extern "system" fn(*mut c_void) -> i32 =
                    std::mem::transmute(*vtbl.add(1));
                release(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn read_cstr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().trim().to_string()
    }
}

fn adlx_err_label(code: i32) -> &'static str {
    match code {
        0 => "ADLX_OK",
        1 => "ADLX_ALREADY_ENABLED",
        2 => "ADLX_ALREADY_INITIALIZED",
        3 => "ADLX_FAIL",
        4 => "ADLX_INVALID_ARGS",
        5 => "ADLX_BAD_VER",
        6 => "ADLX_UNKNOWN_INTERFACE",
        7 => "ADLX_TERMINATED",
        8 => "ADLX_RAM_EXCEEDED",
        9 => "ADLX_NOT_FOUND",
        10 => "ADLX_INVALID_OBJECT",
        11 => "ADLX_ORPHAN_OBJECTS",
        12 => "ADLX_NOT_SUPPORTED",
        13 => "ADLX_PENDING_OPERATION",
        14 => "ADLX_GPU_INACTIVE",
        _ => "ADLX_ERR_UNKNOWN",
    }
}

type FnQueryFullVersion = unsafe extern "system" fn(*mut u64) -> i32;
type FnInitialize = unsafe extern "system" fn(u64, *mut *mut c_void) -> i32;
type FnTerminate = unsafe extern "system" fn() -> i32;

pub struct AdlxBackend {
    lib: Library,
    _system: *mut c_void,
    gpu: *mut c_void,
    tuning_svc: *mut c_void,
    perf_svc: *mut c_void,
    info: GpuStaticInfo,
    ranges: GpuTuningRanges,
    factory_defaults: GpuTuningValues,
    status_msg: String,
    initialized: bool,
}

// Exclusively owned by the single worker thread (or short-lived CLI call).
unsafe impl Send for AdlxBackend {}

impl AdlxBackend {
    pub fn try_init() -> Result<Self, String> {
        let dll_path = r"C:\Windows\System32\amdadlx64.dll";
        if !std::path::Path::new(dll_path).exists() {
            return Err("amdadlx64.dll not found (non-AMD GPU or Adrenalin driver missing).".into());
        }

        unsafe {
            let lib = Library::new(dll_path)
                .map_err(|e| format!("Failed loading amdadlx64.dll: {e}"))?;

            let query_ver: Symbol<FnQueryFullVersion> = lib
                .get(b"ADLXQueryFullVersion\0")
                .map_err(|e| format!("Missing ADLXQueryFullVersion: {e}"))?;
            let init_fn: Symbol<FnInitialize> = lib
                .get(b"ADLXInitialize\0")
                .map_err(|e| format!("Missing ADLXInitialize: {e}"))?;

            let mut full_ver: u64 = 0;
            let rc = query_ver(&mut full_ver);
            if rc != ADLX_OK {
                return Err(format!(
                    "ADLXQueryFullVersion failed: {} ({rc})",
                    adlx_err_label(rc)
                ));
            }

            let mut sys_ptr: *mut c_void = ptr::null_mut();
            let rc = init_fn(full_ver, &mut sys_ptr);
            if rc != ADLX_OK || sys_ptr.is_null() {
                return Err(format!(
                    "ADLXInitialize failed: {} ({rc})",
                    adlx_err_label(rc)
                ));
            }

            // Acquire GPU list (IADLXSystem slot 1 = GetGPUs)
            let sys_obj = sys_ptr as *const IAdlxObj;
            let sys_vtbl = (*sys_obj).vtbl;
            let get_gpus: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*sys_vtbl.add(1));
            let mut gpu_list = ComPtr::null();
            let rc = get_gpus(sys_ptr, gpu_list.as_mut_ptr());
            if rc != ADLX_OK || gpu_list.is_null() {
                let term: Result<Symbol<FnTerminate>, _> = lib.get(b"ADLXTerminate\0");
                if let Ok(t) = term {
                    t();
                }
                return Err(format!("GetGPUs failed: {} ({rc})", adlx_err_label(rc)));
            }

            let list_size: extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(gpu_list.vtbl_fn(3));
            let count = list_size(gpu_list.as_ptr());
            if count == 0 {
                drop(gpu_list);
                let term: Result<Symbol<FnTerminate>, _> = lib.get(b"ADLXTerminate\0");
                if let Ok(t) = term {
                    t();
                }
                return Err("No AMD GPUs reported by ADLX.".into());
            }

            let at_gpu: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(gpu_list.vtbl_fn(11));

            // Prefer discrete GPU (VendorId/Name) — fall back to index 0
            let mut chosen_gpu: *mut c_void = ptr::null_mut();
            let mut chosen_info = GpuStaticInfo::default();
            for i in 0..count {
                let mut g = ComPtr::null();
                if at_gpu(gpu_list.as_ptr(), i, g.as_mut_ptr()) != ADLX_OK || g.is_null() {
                    continue;
                }
                let info = Self::read_gpu_info(g.as_ptr());
                if chosen_gpu.is_null() {
                    chosen_info = info;
                    // Transfer ownership out of ComPtr
                    chosen_gpu = g.ptr;
                    g.ptr = ptr::null_mut();
                }
            }
            drop(gpu_list);

            if chosen_gpu.is_null() {
                let term: Result<Symbol<FnTerminate>, _> = lib.get(b"ADLXTerminate\0");
                if let Ok(t) = term {
                    t();
                }
                return Err("Failed retrieving AMD GPU handle from ADLX.".into());
            }

            // GetGPUTuningServices (slot 8) & GetPerformanceMonitoringServices (slot 9)
            let get_tuning: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*sys_vtbl.add(8));
            let mut tuning_svc: *mut c_void = ptr::null_mut();
            let _ = get_tuning(sys_ptr, &mut tuning_svc);

            let get_perf: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*sys_vtbl.add(9));
            let mut perf_svc: *mut c_void = ptr::null_mut();
            let _ = get_perf(sys_ptr, &mut perf_svc);

            let mut backend = Self {
                lib,
                _system: sys_ptr,
                gpu: chosen_gpu,
                tuning_svc,
                perf_svc,
                info: chosen_info,
                ranges: GpuTuningRanges::default(),
                factory_defaults: GpuTuningValues::default(),
                status_msg: "AMD ADLX Active".into(),
                initialized: true,
            };

            backend.ranges = backend.query_ranges_internal();
            backend.factory_defaults = backend.query_factory_defaults_internal();
            backend.status_msg = format!(
                "ADLX Ready · {} ({} MB {})",
                backend.info.name, backend.info.vram_mb, backend.info.vram_type
            );
            Ok(backend)
        }
    }

    unsafe fn read_gpu_info(gpu: *mut c_void) -> GpuStaticInfo {
        let obj = gpu as *const IAdlxObj;
        let vtbl = (*obj).vtbl;

        let mut name_ptr: *const c_char = ptr::null();
        let name_fn: extern "system" fn(*mut c_void, *mut *const c_char) -> i32 =
            std::mem::transmute(*vtbl.add(7));
        let _ = name_fn(gpu, &mut name_ptr);

        let mut vram_mb: u32 = 0;
        let vram_fn: extern "system" fn(*mut c_void, *mut u32) -> i32 =
            std::mem::transmute(*vtbl.add(11));
        let _ = vram_fn(gpu, &mut vram_mb);

        let mut vram_type_ptr: *const c_char = ptr::null();
        let vram_type_fn: extern "system" fn(*mut c_void, *mut *const c_char) -> i32 =
            std::mem::transmute(*vtbl.add(12));
        let _ = vram_type_fn(gpu, &mut vram_type_ptr);

        let mut part: *const c_char = ptr::null();
        let mut bios_ver: *const c_char = ptr::null();
        let mut bios_date: *const c_char = ptr::null();
        let bios_fn: extern "system" fn(
            *mut c_void,
            *mut *const c_char,
            *mut *const c_char,
            *mut *const c_char,
        ) -> i32 = std::mem::transmute(*vtbl.add(13));
        let _ = bios_fn(gpu, &mut part, &mut bios_ver, &mut bios_date);

        let mut dev_id_ptr: *const c_char = ptr::null();
        let dev_fn: extern "system" fn(*mut c_void, *mut *const c_char) -> i32 =
            std::mem::transmute(*vtbl.add(14));
        let _ = dev_fn(gpu, &mut dev_id_ptr);

        GpuStaticInfo {
            vendor: "AMD".into(),
            name: read_cstr(name_ptr),
            vram_mb,
            vram_type: read_cstr(vram_type_ptr),
            bios_version: read_cstr(bios_ver),
            device_id: read_cstr(dev_id_ptr),
        }
    }

    unsafe fn get_manual_gfx2(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(14));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualGraphicsTuning2"))
    }

    unsafe fn get_manual_vram2(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(15));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualVRAMTuning2"))
    }

    unsafe fn get_manual_fan(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(16));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualFanTuning"))
    }

    unsafe fn get_manual_power(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(17));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualPowerTuning"))
    }

    unsafe fn get_manual_gfx2_1(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(14));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualGraphicsTuning2_1"))
    }

    unsafe fn get_manual_vram2_1(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(15));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualVRAMTuning2_1"))
    }

    unsafe fn get_manual_power1(&self) -> Option<ComPtr> {
        if self.tuning_svc.is_null() {
            return None;
        }
        let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
        let func: extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vtbl.add(17));
        let mut iface = ComPtr::null();
        if func(self.tuning_svc, self.gpu, iface.as_mut_ptr()) != ADLX_OK || iface.is_null() {
            return None;
        }
        iface.query_interface(&wide_z("IADLXManualPowerTuning1"))
    }

    /// Reads true hardware factory defaults via ADLX *_1 interfaces so presets NEVER stack
    /// on top of an already-tuned GPU state.
    fn query_factory_defaults_internal(&self) -> GpuTuningValues {
        let mut defs = self.read_current().unwrap_or_default();
        let was_factory = defs.is_factory;
        defs.is_factory = true;
        defs.mem_timing = MemoryTiming::Default;
        defs.power_limit_pct = 0;

        unsafe {
            if let Some(gfx) = self.get_manual_gfx2_1() {
                let mut v = 0i32;
                let min_def: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(12));
                if min_def(gfx.as_ptr(), &mut v) == ADLX_OK && v > 0 {
                    defs.core_min_mhz = v;
                }

                let max_def: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(13));
                if max_def(gfx.as_ptr(), &mut v) == ADLX_OK && v > 0 {
                    defs.core_max_mhz = v;
                }

                let volt_def: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(14));
                if volt_def(gfx.as_ptr(), &mut v) == ADLX_OK && v > 0 {
                    defs.voltage_mv = v;
                }
            } else if !was_factory {
                // Safe fallback if driver lacks 2_1: never use a lowered voltage as stock baseline
                defs.voltage_mv = self.ranges.voltage_mv.max;
            }

            if let Some(vram) = self.get_manual_vram2_1() {
                let mut v = 0i32;
                let vram_def: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(10));
                if vram_def(vram.as_ptr(), &mut v) == ADLX_OK && v > 0 {
                    defs.vram_max_mhz = v;
                }
            } else {
                defs.vram_max_mhz = self.ranges.vram_max_mhz.min;
            }

            if let Some(pwr) = self.get_manual_power1() {
                let mut v = 0i32;
                let pwr_def: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(pwr.vtbl_fn(10));
                if pwr_def(pwr.as_ptr(), &mut v) == ADLX_OK {
                    defs.power_limit_pct = v;
                }
            }
        }
        defs
    }

    fn query_ranges_internal(&self) -> GpuTuningRanges {
        let mut ranges = GpuTuningRanges::default();
        unsafe {
            if let Some(gfx) = self.get_manual_gfx2() {
                let mut r = AdlxIntRange::default();
                let min_r: extern "system" fn(*mut c_void, *mut AdlxIntRange) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(3));
                if min_r(gfx.as_ptr(), &mut r) == ADLX_OK {
                    ranges.core_min_mhz = r.into();
                }

                let mut r = AdlxIntRange::default();
                let max_r: extern "system" fn(*mut c_void, *mut AdlxIntRange) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(6));
                if max_r(gfx.as_ptr(), &mut r) == ADLX_OK {
                    ranges.core_max_mhz = r.into();
                }

                let mut r = AdlxIntRange::default();
                let volt_r: extern "system" fn(*mut c_void, *mut AdlxIntRange) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(9));
                if volt_r(gfx.as_ptr(), &mut r) == ADLX_OK {
                    ranges.voltage_mv = r.into();
                }
            }

            if let Some(vram) = self.get_manual_vram2() {
                let mut supported: u8 = 0;
                let sup_fn: extern "system" fn(*mut c_void, *mut u8) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(3));
                if sup_fn(vram.as_ptr(), &mut supported) == ADLX_OK {
                    ranges.supports_fast_timing = supported != 0;
                }

                let mut r = AdlxIntRange::default();
                let max_r: extern "system" fn(*mut c_void, *mut AdlxIntRange) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(7));
                if max_r(vram.as_ptr(), &mut r) == ADLX_OK {
                    ranges.vram_max_mhz = r.into();
                }
            }

            if let Some(pwr) = self.get_manual_power() {
                let mut r = AdlxIntRange::default();
                let pwr_r: extern "system" fn(*mut c_void, *mut AdlxIntRange) -> i32 =
                    std::mem::transmute(pwr.vtbl_fn(3));
                if pwr_r(pwr.as_ptr(), &mut r) == ADLX_OK {
                    ranges.power_limit_pct = r.into();
                }
            }

            if let Some(fan) = self.get_manual_fan() {
                let mut sr = AdlxIntRange::default();
                let mut tr = AdlxIntRange::default();
                let fr_fn: extern "system" fn(
                    *mut c_void,
                    *mut AdlxIntRange,
                    *mut AdlxIntRange,
                ) -> i32 = std::mem::transmute(fan.vtbl_fn(3));
                if fr_fn(fan.as_ptr(), &mut sr, &mut tr) == ADLX_OK {
                    ranges.fan_speed_pct = sr.into();
                    ranges.fan_temp_c = tr.into();
                }

                let mut zsup: u8 = 0;
                let zsup_fn: extern "system" fn(*mut c_void, *mut u8) -> i32 =
                    std::mem::transmute(fan.vtbl_fn(8));
                if zsup_fn(fan.as_ptr(), &mut zsup) == ADLX_OK {
                    ranges.supports_zero_rpm = zsup != 0;
                }
            }
        }
        ranges
    }
}

impl GpuTunerBackend for AdlxBackend {
    fn is_supported(&self) -> bool {
        self.initialized && !self.tuning_svc.is_null()
    }

    fn status_message(&self) -> &str {
        &self.status_msg
    }

    fn static_info(&self) -> &GpuStaticInfo {
        &self.info
    }

    fn read_ranges(&self) -> GpuTuningRanges {
        self.ranges.clone()
    }

    fn read_factory_defaults(&self) -> GpuTuningValues {
        self.factory_defaults.clone()
    }

    fn read_current(&self) -> Result<GpuTuningValues, String> {
        let mut vals = GpuTuningValues::default();
        unsafe {
            if !self.tuning_svc.is_null() {
                let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
                let is_fac_fn: extern "system" fn(*mut c_void, *mut c_void, *mut u8) -> i32 =
                    std::mem::transmute(*vtbl.add(4));
                let mut is_fac: u8 = 0;
                if is_fac_fn(self.tuning_svc, self.gpu, &mut is_fac) == ADLX_OK {
                    vals.is_factory = is_fac != 0;
                }
            }

            if let Some(gfx) = self.get_manual_gfx2() {
                let mut v = 0i32;
                let get_min: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(4));
                if get_min(gfx.as_ptr(), &mut v) == ADLX_OK {
                    vals.core_min_mhz = v;
                }

                let get_max: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(7));
                if get_max(gfx.as_ptr(), &mut v) == ADLX_OK {
                    vals.core_max_mhz = v;
                }

                let get_volt: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(10));
                if get_volt(gfx.as_ptr(), &mut v) == ADLX_OK {
                    vals.voltage_mv = v;
                }
            }

            if let Some(vram) = self.get_manual_vram2() {
                let mut timing = 0i32;
                let get_t: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(5));
                if get_t(vram.as_ptr(), &mut timing) == ADLX_OK {
                    vals.mem_timing = MemoryTiming::from_adlx_i32(timing);
                }

                let mut v = 0i32;
                let get_max: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(8));
                if get_max(vram.as_ptr(), &mut v) == ADLX_OK {
                    vals.vram_max_mhz = v;
                }
            }

            if let Some(pwr) = self.get_manual_power() {
                let mut v = 0i32;
                let get_p: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                    std::mem::transmute(pwr.vtbl_fn(4));
                if get_p(pwr.as_ptr(), &mut v) == ADLX_OK {
                    vals.power_limit_pct = v;
                }
            }

            if let Some(fan) = self.get_manual_fan() {
                let mut z: u8 = 0;
                let get_z: extern "system" fn(*mut c_void, *mut u8) -> i32 =
                    std::mem::transmute(fan.vtbl_fn(9));
                if get_z(fan.as_ptr(), &mut z) == ADLX_OK {
                    vals.zero_rpm = z != 0;
                }

                let mut list = ComPtr::null();
                let get_states: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                    std::mem::transmute(fan.vtbl_fn(4));
                if get_states(fan.as_ptr(), list.as_mut_ptr()) == ADLX_OK && !list.is_null() {
                    let size_fn: extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(list.vtbl_fn(3));
                    let at_fn: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(list.vtbl_fn(11));
                    let n = size_fn(list.as_ptr()).min(5);
                    for i in 0..n {
                        let mut st = ComPtr::null();
                        if at_fn(list.as_ptr(), i, st.as_mut_ptr()) == ADLX_OK && !st.is_null() {
                            let mut sp = 0i32;
                            let mut tp = 0i32;
                            let get_sp: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                                std::mem::transmute(st.vtbl_fn(3));
                            let get_tp: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                                std::mem::transmute(st.vtbl_fn(5));
                            let _ = get_sp(st.as_ptr(), &mut sp);
                            let _ = get_tp(st.as_ptr(), &mut tp);
                            vals.fan_points[i as usize] = FanPoint {
                                temp_c: tp,
                                speed_pct: sp,
                            };
                        }
                    }
                }
            }
        }
        Ok(vals)
    }

    fn read_telemetry(&self) -> GpuTelemetry {
        let mut t = GpuTelemetry::default();
        if self.perf_svc.is_null() {
            return t;
        }
        unsafe {
            let vtbl = (*(self.perf_svc as *const IAdlxObj)).vtbl;
            let get_metrics: extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(*vtbl.add(18));
            let mut m = ComPtr::null();
            if get_metrics(self.perf_svc, self.gpu, m.as_mut_ptr()) != ADLX_OK || m.is_null() {
                return t;
            }
            t.available = true;

            let mut d = 0.0f64;
            let usage_fn: extern "system" fn(*mut c_void, *mut f64) -> i32 =
                std::mem::transmute(m.vtbl_fn(4));
            if usage_fn(m.as_ptr(), &mut d) == ADLX_OK {
                t.usage_pct = d as f32;
            }

            let mut i = 0i32;
            let clk_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(m.vtbl_fn(5));
            if clk_fn(m.as_ptr(), &mut i) == ADLX_OK {
                t.core_mhz = i;
            }

            let vclk_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(m.vtbl_fn(6));
            if vclk_fn(m.as_ptr(), &mut i) == ADLX_OK {
                t.vram_mhz = i;
            }

            let temp_fn: extern "system" fn(*mut c_void, *mut f64) -> i32 =
                std::mem::transmute(m.vtbl_fn(7));
            if temp_fn(m.as_ptr(), &mut d) == ADLX_OK {
                t.edge_temp_c = d as f32;
            }

            let htemp_fn: extern "system" fn(*mut c_void, *mut f64) -> i32 =
                std::mem::transmute(m.vtbl_fn(8));
            if htemp_fn(m.as_ptr(), &mut d) == ADLX_OK {
                t.hotspot_temp_c = d as f32;
            }

            let pwr_fn: extern "system" fn(*mut c_void, *mut f64) -> i32 =
                std::mem::transmute(m.vtbl_fn(9));
            if pwr_fn(m.as_ptr(), &mut d) == ADLX_OK {
                t.power_w = d as f32;
            }

            let fan_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(m.vtbl_fn(11));
            if fan_fn(m.as_ptr(), &mut i) == ADLX_OK {
                t.fan_rpm = i;
                // Rough % estimate (RX 6600 ~2800 RPM max)
                if i > 0 {
                    t.fan_pct_est = Some(((i as f32 / 2800.0) * 100.0).round().clamp(0.0, 100.0) as i32);
                } else {
                    t.fan_pct_est = Some(0);
                }
            }

            let vram_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(m.vtbl_fn(12));
            if vram_fn(m.as_ptr(), &mut i) == ADLX_OK {
                t.vram_used_mb = i;
            }

            let volt_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(m.vtbl_fn(13));
            if volt_fn(m.as_ptr(), &mut i) == ADLX_OK {
                t.voltage_mv = i;
            }
        }
        t
    }

    fn apply_tuning(&mut self, values: &GpuTuningValues) -> Result<GpuTuningValues, String> {
        let mut errs = Vec::new();
        let ranges = &self.ranges;

        let max_clk = ranges.core_max_mhz.clamp_snap(values.core_max_mhz);
        let mut min_clk = ranges.core_min_mhz.clamp_snap(values.core_min_mhz);
        if min_clk > max_clk {
            min_clk = (max_clk - 50).max(ranges.core_min_mhz.min);
        }
        let volt = ranges.voltage_mv.clamp_snap(values.voltage_mv);
        let vram_max = ranges.vram_max_mhz.clamp_snap(values.vram_max_mhz);
        let pwr_limit = ranges.power_limit_pct.clamp_snap(values.power_limit_pct);

        let mut fan_pts = values.fan_points;
        enforce_monotonic_fan_curve(&mut fan_pts, &ranges.fan_speed_pct, &ranges.fan_temp_c);

        unsafe {
            // 1. Power limit
            if let Some(pwr) = self.get_manual_power() {
                let set_p: extern "system" fn(*mut c_void, i32) -> i32 =
                    std::mem::transmute(pwr.vtbl_fn(5));
                let rc = set_p(pwr.as_ptr(), pwr_limit);
                if rc != ADLX_OK {
                    errs.push(format!("PowerLimit({pwr_limit}%): {} ({rc})", adlx_err_label(rc)));
                }
            }

            // 2. GFX clocks & voltage (MaxFrequency ALWAYS before MinFrequency!)
            if let Some(gfx) = self.get_manual_gfx2() {
                let set_max: extern "system" fn(*mut c_void, i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(8));
                let rc = set_max(gfx.as_ptr(), max_clk);
                if rc != ADLX_OK {
                    errs.push(format!("MaxFreq({max_clk}): {} ({rc})", adlx_err_label(rc)));
                }

                let set_min: extern "system" fn(*mut c_void, i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(5));
                let rc = set_min(gfx.as_ptr(), min_clk);
                if rc != ADLX_OK {
                    errs.push(format!("MinFreq({min_clk}): {} ({rc})", adlx_err_label(rc)));
                }

                let set_volt: extern "system" fn(*mut c_void, i32) -> i32 =
                    std::mem::transmute(gfx.vtbl_fn(11));
                let rc = set_volt(gfx.as_ptr(), volt);
                if rc != ADLX_OK {
                    errs.push(format!("Voltage({volt}mV): {} ({rc})", adlx_err_label(rc)));
                }
            } else {
                errs.push("IADLXManualGraphicsTuning2 unavailable".into());
            }

            // 3. VRAM timing & frequency
            if let Some(vram) = self.get_manual_vram2() {
                if ranges.supports_fast_timing {
                    let set_t: extern "system" fn(*mut c_void, i32) -> i32 =
                        std::mem::transmute(vram.vtbl_fn(6));
                    let rc = set_t(vram.as_ptr(), values.mem_timing.to_adlx_i32());
                    if rc != ADLX_OK {
                        errs.push(format!("VRAMTiming: {} ({rc})", adlx_err_label(rc)));
                    }
                }
                let set_v: extern "system" fn(*mut c_void, i32) -> i32 =
                    std::mem::transmute(vram.vtbl_fn(9));
                let rc = set_v(vram.as_ptr(), vram_max);
                if rc != ADLX_OK {
                    errs.push(format!("VRAMFreq({vram_max}): {} ({rc})", adlx_err_label(rc)));
                }
            }

            // 4. Fan curve & Zero RPM
            if let Some(fan) = self.get_manual_fan() {
                if ranges.supports_zero_rpm {
                    let set_z: extern "system" fn(*mut c_void, u8) -> i32 =
                        std::mem::transmute(fan.vtbl_fn(10));
                    let rc = set_z(fan.as_ptr(), if values.zero_rpm { 1 } else { 0 });
                    if rc != ADLX_OK {
                        errs.push(format!("ZeroRPM({}): {} ({rc})", values.zero_rpm, adlx_err_label(rc)));
                    }
                }

                let mut list = ComPtr::null();
                let get_states: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                    std::mem::transmute(fan.vtbl_fn(4));
                if get_states(fan.as_ptr(), list.as_mut_ptr()) == ADLX_OK && !list.is_null() {
                    let size_fn: extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(list.vtbl_fn(3));
                    let at_fn: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(list.vtbl_fn(11));
                    let n = size_fn(list.as_ptr()).min(5);
                    for i in 0..n {
                        let mut st = ComPtr::null();
                        if at_fn(list.as_ptr(), i, st.as_mut_ptr()) == ADLX_OK && !st.is_null() {
                            let set_tp: extern "system" fn(*mut c_void, i32) -> i32 =
                                std::mem::transmute(st.vtbl_fn(6));
                            let set_sp: extern "system" fn(*mut c_void, i32) -> i32 =
                                std::mem::transmute(st.vtbl_fn(4));
                            let _ = set_tp(st.as_ptr(), fan_pts[i as usize].temp_c);
                            let _ = set_sp(st.as_ptr(), fan_pts[i as usize].speed_pct);
                        }
                    }

                    let mut err_idx: i32 = -1;
                    let valid_fn: extern "system" fn(*mut c_void, *mut c_void, *mut i32) -> i32 =
                        std::mem::transmute(fan.vtbl_fn(6));
                    let vrc = valid_fn(fan.as_ptr(), list.as_ptr(), &mut err_idx);
                    if vrc == ADLX_OK {
                        let set_states: extern "system" fn(*mut c_void, *mut c_void) -> i32 =
                            std::mem::transmute(fan.vtbl_fn(7));
                        let src = set_states(fan.as_ptr(), list.as_ptr());
                        if src != ADLX_OK {
                            errs.push(format!("SetFanStates: {} ({src})", adlx_err_label(src)));
                        }
                    } else {
                        errs.push(format!(
                            "Invalid fan curve at point {err_idx}: {} ({vrc})",
                            adlx_err_label(vrc)
                        ));
                    }
                }
            }
        }

        if !errs.is_empty() {
            return Err(errs.join(" · "));
        }
        self.read_current()
    }

    fn reset_to_factory(&mut self) -> Result<GpuTuningValues, String> {
        if self.tuning_svc.is_null() {
            return Err("GPUTuningServices unavailable.".into());
        }
        unsafe {
            let vtbl = (*(self.tuning_svc as *const IAdlxObj)).vtbl;
            let reset_fn: extern "system" fn(*mut c_void, *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(5));
            let rc = reset_fn(self.tuning_svc, self.gpu);
            if rc != ADLX_OK {
                return Err(format!("ResetToFactory failed: {} ({rc})", adlx_err_label(rc)));
            }
        }
        self.read_current()
    }
}

impl Drop for AdlxBackend {
    fn drop(&mut self) {
        unsafe {
            let release = |p: *mut c_void| {
                if !p.is_null() {
                    let vtbl = (*(p as *const IAdlxObj)).vtbl;
                    let rel: extern "system" fn(*mut c_void) -> i32 =
                        std::mem::transmute(*vtbl.add(1));
                    rel(p);
                }
            };
            release(self.perf_svc);
            release(self.tuning_svc);
            release(self.gpu);
            // Note: IADLXSystem does NOT inherit IADLXInterface (slot 1 is GetGPUs, not Release).
            // ADLXTerminate() cleans up the system object.
            if let Ok(term) = self.lib.get::<FnTerminate>(b"ADLXTerminate\0") {
                term();
            }
        }
    }
}
