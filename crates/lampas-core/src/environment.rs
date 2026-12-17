use crate::binary::{Error as BinaryError, Reader, Writer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatingSystem {
    Windows,
    MacOs,
    Linux,
    Android,
}

impl OperatingSystem {
    pub const fn code(self) -> u8 {
        match self {
            Self::Windows => 0,
            Self::MacOs => 1,
            Self::Linux => 2,
            Self::Android => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Windows),
            1 => Some(Self::MacOs),
            2 => Some(Self::Linux),
            3 => Some(Self::Android),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Linux => "Linux",
            Self::Android => "Android",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Architecture {
    X86_64,
    AArch64,
    X86,
    Armv7,
}

impl Architecture {
    pub const fn code(self) -> u8 {
        match self {
            Self::X86_64 => 0,
            Self::AArch64 => 1,
            Self::X86 => 2,
            Self::Armv7 => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::X86_64),
            1 => Some(Self::AArch64),
            2 => Some(Self::X86),
            3 => Some(Self::Armv7),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::AArch64 => "aarch64",
            Self::X86 => "x86",
            Self::Armv7 => "armv7",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::AArch64),
            "x86" => Some(Self::X86),
            "arm" => Some(Self::Armv7),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub serial: Option<String>,
    pub model: String,
    pub build: String,
    pub soc: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureEnvironment {
    pub os: OperatingSystem,
    pub architecture: Architecture,
    pub machine: Option<String>,
    pub device: Option<DeviceIdentity>,
}

impl CaptureEnvironment {
    pub fn current() -> Self {
        let os = match std::env::consts::OS {
            "windows" => OperatingSystem::Windows,
            "macos" => OperatingSystem::MacOs,
            "linux" => OperatingSystem::Linux,
            "android" => OperatingSystem::Android,
            other => panic!("lampas does not define a capture environment for target os {other}"),
        };
        let architecture = Architecture::from_name(std::env::consts::ARCH).unwrap_or_else(|| {
            panic!(
                "lampas does not define a capture environment for architecture {}",
                std::env::consts::ARCH
            )
        });
        let machine = match os {
            OperatingSystem::Android => None,
            OperatingSystem::Windows | OperatingSystem::MacOs | OperatingSystem::Linux => {
                machine_name()
            }
        };
        let device = match os {
            OperatingSystem::Android => android_device(),
            _ => None,
        };
        Self {
            os,
            architecture,
            machine,
            device,
        }
    }

    pub fn is_android(&self) -> bool {
        self.os == OperatingSystem::Android
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<(), BinaryError> {
        writer.u8(1);
        writer.u8(self.os.code());
        writer.u8(self.architecture.code());
        put_optional_string(writer, self.machine.as_deref());
        match &self.device {
            Some(device) => {
                writer.bool(true);
                put_optional_string(writer, device.serial.as_deref());
                writer.string(&device.model)?;
                writer.string(&device.build)?;
                writer.string(&device.soc)?;
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, BinaryError> {
        let version = reader.u8()?;
        if version != 1 {
            return Err(BinaryError::Discriminant {
                kind: "capture environment version",
                value: u32::from(version),
            });
        }
        let os_code = reader.u8()?;
        let os = OperatingSystem::from_code(os_code).ok_or(BinaryError::Discriminant {
            kind: "operating system",
            value: u32::from(os_code),
        })?;
        let architecture_code = reader.u8()?;
        let architecture =
            Architecture::from_code(architecture_code).ok_or(BinaryError::Discriminant {
                kind: "architecture",
                value: u32::from(architecture_code),
            })?;
        let machine = get_optional_string(reader)?;
        let device = if reader.bool()? {
            Some(DeviceIdentity {
                serial: get_optional_string(reader)?,
                model: reader.string()?,
                build: reader.string()?,
                soc: reader.string()?,
            })
        } else {
            None
        };
        Ok(Self {
            os,
            architecture,
            machine,
            device,
        })
    }

    pub fn describe(&self) -> String {
        let mut text = format!("{} {}", self.os.name(), self.architecture.name());
        if let Some(device) = &self.device {
            if !device.model.is_empty() {
                text.push(' ');
                text.push_str(&device.model);
            }
            if !device.build.is_empty() {
                text.push_str(" build ");
                text.push_str(&device.build);
            }
        } else if let Some(machine) = &self.machine {
            text.push(' ');
            text.push_str(machine);
        }
        text
    }
}

#[cfg(windows)]
fn machine_name() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|value| !value.is_empty())
}

#[cfg(unix)]
fn machine_name() -> Option<String> {
    let mut buffer = [0u8; 256];
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    if result != 0 {
        return None;
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

#[cfg(not(any(windows, unix)))]
fn machine_name() -> Option<String> {
    None
}

fn put_optional_string(writer: &mut Writer, value: Option<&str>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.string(value).expect("lampas optional string fits");
        }
        None => writer.bool(false),
    }
}

fn get_optional_string(reader: &mut Reader<'_>) -> Result<Option<String>, BinaryError> {
    if reader.bool()? {
        Ok(Some(reader.string()?))
    } else {
        Ok(None)
    }
}

#[cfg(target_os = "android")]
fn android_property(name: &str) -> Option<String> {
    use std::ffi::{CString, c_char};

    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> std::ffi::c_int;
    }

    let name = CString::new(name).ok()?;
    let mut value = [0u8; 92];
    let length =
        unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr().cast::<c_char>()) };
    if length <= 0 {
        return None;
    }
    let length = usize::try_from(length).ok()?.min(value.len());
    let bytes = &value[..length];
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(target_os = "android")]
fn android_device() -> Option<DeviceIdentity> {
    let serial = android_property("ro.serialno").or_else(|| android_property("ro.boot.serialno"));
    let model = android_property("ro.product.model").unwrap_or_default();
    let build = android_property("ro.build.fingerprint").unwrap_or_default();
    let soc = android_property("ro.soc.model").unwrap_or_default();
    if serial.is_none() && model.is_empty() && build.is_empty() && soc.is_empty() {
        None
    } else {
        Some(DeviceIdentity {
            serial,
            model,
            build,
            soc,
        })
    }
}

#[cfg(not(target_os = "android"))]
fn android_device() -> Option<DeviceIdentity> {
    None
}
