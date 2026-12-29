use crate::types::{FanBackend, FanMode, SensorSnapshot};

pub const FAN_ID_CPU: u32 = 1;
pub const FAN_ID_GPU: u32 = 4;

pub const BEHAVIOR_AUTO: u64 = 0x410009;
pub const BEHAVIOR_MAX: u64 = 0x820009;
pub const BEHAVIOR_CUSTOM: u64 = 0xC30009;

pub const SYSINFO_CPU_TEMP: u32 = 0x0101;
pub const SYSINFO_CPU_RPM: u32 = 0x0201;
pub const SYSINFO_SYS_TEMP: u32 = 0x0301;
pub const SYSINFO_GPU_RPM: u32 = 0x0601;
pub const SYSINFO_GPU_TEMP: u32 = 0x0A01;

pub fn encode_fan_speed(fan_id: u32, pct: u8) -> u64 {
    fan_id as u64 | ((pct.min(100) as u64) << 8)
}

pub fn encode_behavior(mode: FanMode) -> u64 {
    match mode {
        FanMode::Auto => BEHAVIOR_AUTO,
        FanMode::Max => BEHAVIOR_MAX,
        FanMode::Custom => BEHAVIOR_CUSTOM,
    }
}

pub fn decode_sysinfo(raw: u64) -> Result<u16, String> {
    if (raw & 0xFF) != 0 {
        return Err(format!("Acer WMI sysinfo returned error status: 0x{raw:x}"));
    }
    Ok(((raw >> 8) & 0xFFFF) as u16)
}

/// In-memory backend for unit tests and non-Acer development.
#[derive(Debug, Clone)]
pub struct MockBackend {
    pub sensors: SensorSnapshot,
    pub mode: FanMode,
    pub cpu_pct: u8,
    pub gpu_pct: u8,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self {
            sensors: SensorSnapshot {
                cpu_temp_c: 50,
                gpu_temp_c: 45,
                sys_temp_c: 38,
                cpu_rpm: 2400,
                gpu_rpm: 2100,
            },
            mode: FanMode::Auto,
            cpu_pct: 0,
            gpu_pct: 0,
        }
    }
}

impl FanBackend for MockBackend {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn read_sensors(&mut self) -> Result<SensorSnapshot, String> {
        Ok(self.sensors)
    }

    fn set_mode(&mut self, mode: FanMode) -> Result<(), String> {
        self.mode = mode;
        Ok(())
    }

    fn set_fan_speeds(&mut self, cpu_pct: u8, gpu_pct: u8) -> Result<(), String> {
        self.cpu_pct = cpu_pct.min(100);
        self.gpu_pct = gpu_pct.min(100);
        Ok(())
    }
}

#[cfg(windows)]
mod wmi_impl {
    use super::*;
    use windows::core::{w, BSTR, VARIANT};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
        RPC_C_IMP_LEVEL_IMPERSONATE,
    };

    const RPC_C_AUTHN_WINNT: u32 = 10;
    const RPC_C_AUTHZ_NONE: u32 = 0;
    use windows::Win32::System::Variant::{
        VariantClear, VT_BSTR, VT_I4, VT_I8, VT_UI4, VT_UI8,
    };
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator,
        WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_FLAG_RETURN_WBEM_COMPLETE,
        WBEM_INFINITE,
    };

    pub struct AcerWmiBackend {
        services: Option<IWbemServices>,
        class_obj: Option<IWbemClassObject>,
        instance_path: String,
        com_initialized: bool,
    }

    // COM apartment is MTA (COINIT_MULTITHREADED), safe to move across threads.
    unsafe impl Send for AcerWmiBackend {}

    impl AcerWmiBackend {
        pub fn connect() -> Result<Self, String> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                let com_initialized = if hr.is_ok() {
                    true
                } else if hr == RPC_E_CHANGED_MODE {
                    false
                } else {
                    return Err(format!("CoInitializeEx failed: {hr:?}"));
                };

                let result = (|| -> Result<(IWbemServices, IWbemClassObject, String), String> {
                    let locator: IWbemLocator =
                        CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                            .map_err(|e| format!("CoCreateInstance(WbemLocator) failed: {e}"))?;

                    let services = locator
                        .ConnectServer(
                            &BSTR::from(r"root\WMI"),
                            &BSTR::new(),
                            &BSTR::new(),
                            &BSTR::new(),
                            0,
                            &BSTR::new(),
                            None,
                        )
                        .map_err(|e| format!("ConnectServer(root\\WMI) failed: {e}"))?;

                    CoSetProxyBlanket(
                        &services,
                        RPC_C_AUTHN_WINNT,
                        RPC_C_AUTHZ_NONE,
                        None,
                        RPC_C_AUTHN_LEVEL_CALL,
                        RPC_C_IMP_LEVEL_IMPERSONATE,
                        None,
                        EOAC_NONE,
                    )
                    .map_err(|e| format!("CoSetProxyBlanket failed: {e}"))?;

                    let mut class_obj: Option<IWbemClassObject> = None;
                    services
                        .GetObject(
                            &BSTR::from("AcerGamingFunction"),
                            WBEM_FLAG_RETURN_WBEM_COMPLETE,
                            None,
                            Some(&mut class_obj),
                            None,
                        )
                        .map_err(|e| format!("GetObject(AcerGamingFunction) failed: {e}"))?;
                    let class_obj =
                        class_obj.ok_or_else(|| "AcerGamingFunction class not found".to_string())?;

                    let enumerator = services
                        .ExecQuery(
                            &BSTR::from("WQL"),
                            &BSTR::from("SELECT * FROM AcerGamingFunction"),
                            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                            None,
                        )
                        .map_err(|e| format!("ExecQuery(AcerGamingFunction) failed: {e}"))?;

                    let mut objs: [Option<IWbemClassObject>; 1] = [None];
                    let mut returned = 0u32;
                    enumerator
                        .Next(WBEM_INFINITE, &mut objs, &mut returned)
                        .ok()
                        .map_err(|e| format!("enumerator.Next failed: {e}"))?;
                    let instance = objs[0]
                        .take()
                        .ok_or_else(|| "no AcerGamingFunction instance found".to_string())?;

                    let mut relpath_var = VARIANT::default();
                    instance
                        .Get(w!("__RELPATH"), 0, &mut relpath_var, None, None)
                        .map_err(|e| format!("Get(__RELPATH) failed: {e}"))?;
                    let instance_path = variant_to_string(&relpath_var);
                    let _ = VariantClear(&mut relpath_var);
                    let instance_path = instance_path
                        .ok_or_else(|| "AcerGamingFunction __RELPATH is empty".to_string())?;

                    Ok((services, class_obj, instance_path))
                })();

                match result {
                    Ok((services, class_obj, instance_path)) => Ok(Self {
                        services: Some(services),
                        class_obj: Some(class_obj),
                        instance_path,
                        com_initialized,
                    }),
                    Err(e) => {
                        if com_initialized {
                            CoUninitialize();
                        }
                        Err(e)
                    }
                }
            }
        }

        fn exec_method(&self, method: &str, input: VARIANT) -> Result<u64, String> {
            let services = self.services.as_ref().ok_or("WMI services closed")?;
            let class_obj = self.class_obj.as_ref().ok_or("WMI class closed")?;

            unsafe {
                let mut in_params_def: Option<IWbemClassObject> = None;
                class_obj
                    .GetMethod(
                        &BSTR::from(method),
                        0,
                        &mut in_params_def,
                        std::ptr::null_mut(),
                    )
                    .map_err(|e| format!("GetMethod({method}) failed: {e}"))?;
                let in_params_def = in_params_def
                    .ok_or_else(|| format!("GetMethod({method}) returned null schema"))?;
                let in_params = in_params_def
                    .SpawnInstance(0)
                    .map_err(|e| format!("SpawnInstance({method}) failed: {e}"))?;
                in_params
                    .Put(w!("gmInput"), 0, &input, 0)
                    .map_err(|e| format!("Put(gmInput) for {method} failed: {e}"))?;

                let mut out_params: Option<IWbemClassObject> = None;
                services
                    .ExecMethod(
                        &BSTR::from(self.instance_path.as_str()),
                        &BSTR::from(method),
                        Default::default(),
                        None,
                        &in_params,
                        Some(&mut out_params),
                        None,
                    )
                    .map_err(|e| format!("ExecMethod({method}) failed: {e}"))?;

                let out_params = out_params
                    .ok_or_else(|| format!("ExecMethod({method}) returned no output"))?;
                let mut out_var = VARIANT::default();
                out_params
                    .Get(w!("gmOutput"), 0, &mut out_var, None, None)
                    .map_err(|e| format!("Get(gmOutput) for {method} failed: {e}"))?;
                let parsed = variant_to_u64(&out_var);
                let _ = VariantClear(&mut out_var);
                parsed
            }
        }

        fn read_sysinfo(&self, code: u32) -> Result<u16, String> {
            // CIM_UINT32 method inputs must be passed as VT_I4.
            let raw = self.exec_method("GetGamingSysInfo", VARIANT::from(code as i32))?;
            decode_sysinfo(raw)
        }

        fn call_u64_method(&self, method: &str, value: u64) -> Result<(), String> {
            // CIM_UINT64 method inputs must be passed as decimal VT_BSTR for Acer WMI.
            let raw = self.exec_method(method, VARIANT::from(BSTR::from(value.to_string())))?;
            if (raw & 0xFF) != 0 {
                return Err(format!("{method} returned error status: 0x{raw:x}"));
            }
            Ok(())
        }
    }

    impl FanBackend for AcerWmiBackend {
        fn name(&self) -> &'static str {
            "acer-wmi"
        }

        fn read_sensors(&mut self) -> Result<SensorSnapshot, String> {
            Ok(SensorSnapshot {
                cpu_temp_c: self.read_sysinfo(SYSINFO_CPU_TEMP)?,
                gpu_temp_c: self.read_sysinfo(SYSINFO_GPU_TEMP)?,
                sys_temp_c: self.read_sysinfo(SYSINFO_SYS_TEMP)?,
                cpu_rpm: self.read_sysinfo(SYSINFO_CPU_RPM)?,
                gpu_rpm: self.read_sysinfo(SYSINFO_GPU_RPM)?,
            })
        }

        fn set_mode(&mut self, mode: FanMode) -> Result<(), String> {
            self.call_u64_method("SetGamingFanBehavior", encode_behavior(mode))
        }

        fn set_fan_speeds(&mut self, cpu_pct: u8, gpu_pct: u8) -> Result<(), String> {
            self.call_u64_method("SetGamingFanSpeed", encode_fan_speed(FAN_ID_CPU, cpu_pct))?;
            self.call_u64_method("SetGamingFanSpeed", encode_fan_speed(FAN_ID_GPU, gpu_pct))?;
            Ok(())
        }
    }

    impl Drop for AcerWmiBackend {
        fn drop(&mut self) {
            // Release COM interfaces before uninitializing the apartment.
            self.class_obj.take();
            self.services.take();
            if self.com_initialized {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn variant_to_string(v: &VARIANT) -> Option<String> {
        let raw = v.as_raw();
        if raw.Anonymous.Anonymous.vt == VT_BSTR.0 {
            let bstr_ptr = raw.Anonymous.Anonymous.Anonymous.bstrVal;
            if bstr_ptr.is_null() {
                return None;
            }
            // Borrow without taking ownership; caller releases via VariantClear.
            Some(std::mem::ManuallyDrop::new(BSTR::from_raw(bstr_ptr)).to_string())
        } else {
            None
        }
    }

    unsafe fn variant_to_u64(v: &VARIANT) -> Result<u64, String> {
        let raw = v.as_raw();
        let vt = raw.Anonymous.Anonymous.vt;
        let data = &raw.Anonymous.Anonymous.Anonymous;
        if vt == VT_BSTR.0 {
            let bstr_ptr = data.bstrVal;
            if bstr_ptr.is_null() {
                return Err("gmOutput VT_BSTR is null".into());
            }
            let s = std::mem::ManuallyDrop::new(BSTR::from_raw(bstr_ptr)).to_string();
            s.trim()
                .parse::<u64>()
                .map_err(|e| format!("failed to parse gmOutput '{s}' as u64: {e}"))
        } else if vt == VT_UI8.0 {
            Ok(data.ullVal)
        } else if vt == VT_I8.0 {
            Ok(data.llVal as u64)
        } else if vt == VT_I4.0 {
            Ok(data.lVal as u32 as u64)
        } else if vt == VT_UI4.0 {
            Ok(data.ulVal as u64)
        } else {
            Err(format!("unexpected gmOutput VARIANT type: {vt}"))
        }
    }
}

#[cfg(windows)]
pub use wmi_impl::AcerWmiBackend;

#[cfg(not(windows))]
pub struct AcerWmiBackend;

#[cfg(not(windows))]
impl AcerWmiBackend {
    pub fn connect() -> Result<Self, String> {
        Err("Acer WMI backend is only supported on Windows".into())
    }
}

#[cfg(not(windows))]
impl FanBackend for AcerWmiBackend {
    fn name(&self) -> &'static str {
        "acer-wmi"
    }

    fn read_sensors(&mut self) -> Result<SensorSnapshot, String> {
        Err("Acer WMI backend is only supported on Windows".into())
    }

    fn set_mode(&mut self, _mode: FanMode) -> Result<(), String> {
        Err("Acer WMI backend is only supported on Windows".into())
    }

    fn set_fan_speeds(&mut self, _cpu_pct: u8, _gpu_pct: u8) -> Result<(), String> {
        Err("Acer WMI backend is only supported on Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_helpers_match_verified_protocol() {
        assert_eq!(encode_fan_speed(FAN_ID_CPU, 50), 1 | (50 << 8));
        assert_eq!(encode_fan_speed(FAN_ID_GPU, 120), 4 | (100 << 8));
        assert_eq!(encode_fan_speed(FAN_ID_CPU, 0), 1);

        assert_eq!(encode_behavior(FanMode::Auto), BEHAVIOR_AUTO);
        assert_eq!(encode_behavior(FanMode::Max), BEHAVIOR_MAX);
        assert_eq!(encode_behavior(FanMode::Custom), BEHAVIOR_CUSTOM);
    }

    #[test]
    fn decode_sysinfo_valid_and_error() {
        assert_eq!(decode_sysinfo(65 << 8).unwrap(), 65);
        assert_eq!(decode_sysinfo(3200 << 8).unwrap(), 3200);
        assert!(decode_sysinfo(0x01 | (65 << 8)).is_err());
    }

    #[test]
    fn mock_backend_tracks_state() {
        let mut mock = MockBackend::default();
        assert_eq!(mock.name(), "mock");
        assert_eq!(mock.read_sensors().unwrap().cpu_temp_c, 50);

        mock.set_mode(FanMode::Custom).unwrap();
        assert_eq!(mock.mode, FanMode::Custom);

        mock.set_fan_speeds(75, 130).unwrap();
        assert_eq!((mock.cpu_pct, mock.gpu_pct), (75, 100));

        mock.restore_failsafe().unwrap();
        assert_eq!(mock.mode, FanMode::Auto);
    }
}
