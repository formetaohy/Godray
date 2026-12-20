use lampas_environment::Component;

use crate::Error;

pub const ADB_VERSION: &str = "37.0.3";
pub const NDK_VERSION: &str = "30.0.16248370";
pub const D3D12_VERSION: &str = "1.621.0";
pub const DXC_VERSION: &str = "1.10.2611.19";

#[derive(Clone, Copy, Debug)]
pub enum Checksum {
    Sha1(&'static str),
    Sha256(&'static str),
}

impl Checksum {
    pub fn expected(self) -> &'static str {
        match self {
            Self::Sha1(value) | Self::Sha256(value) => value,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub source: &'static str,
    pub target: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub enum Layout {
    StripRoot,
    Selected(&'static [Selection]),
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub version: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub checksum: Checksum,
    pub layout: Layout,
}

const D3D12_ENTRIES: &[Selection] = &[
    Selection {
        source: "build/native/bin/x64/D3D12Core.dll",
        target: "D3D12Core.dll",
    },
    Selection {
        source: "build/native/bin/x64/d3d12SDKLayers.dll",
        target: "d3d12SDKLayers.dll",
    },
];

const DXC_ENTRIES: &[Selection] = &[
    Selection {
        source: "build/native/bin/x64/dxcompiler.dll",
        target: "dxcompiler.dll",
    },
    Selection {
        source: "build/native/bin/x64/dxil.dll",
        target: "dxil.dll",
    },
    Selection {
        source: "build/native/bin/x64/dxc.exe",
        target: "dxc.exe",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    Windows,
    Macos,
    Linux,
}

fn host(component: &'static str) -> Result<Host, Error> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok(Host::Windows),
        ("macos", "aarch64" | "x86_64") => Ok(Host::Macos),
        ("linux", "x86_64") => Ok(Host::Linux),
        (os, arch) => Err(Error::UnsupportedHost {
            component,
            os,
            arch,
        }),
    }
}

pub fn spec(component: Component) -> Result<Spec, Error> {
    if !component.supported() {
        return Err(Error::UnsupportedComponent(component.name()));
    }
    let host = host(component.name())?;
    match component {
        Component::Adb => {
            let (url, size, checksum) = match host {
                Host::Windows => (
                    "https://dl.google.com/android/repository/platform-tools_r37.0.3-win.zip",
                    8_188_601,
                    "7fea85bc18d0480bc81d3603952d666f49496e5a",
                ),
                Host::Macos => (
                    "https://dl.google.com/android/repository/platform-tools_r37.0.3-darwin.zip",
                    16_597_626,
                    "d48920e2650321710b4d15d3acd9e277d59cd55b",
                ),
                Host::Linux => (
                    "https://dl.google.com/android/repository/platform-tools_r37.0.3-linux.zip",
                    9_571_024,
                    "e1579b288a7ae4e9bc28dedec6a154d78b3c04ed",
                ),
            };
            Ok(Spec {
                version: ADB_VERSION,
                url,
                size,
                checksum: Checksum::Sha1(checksum),
                layout: Layout::StripRoot,
            })
        }
        Component::Ndk => {
            let (url, size, checksum) = match host {
                Host::Windows => (
                    "https://dl.google.com/android/repository/android-ndk-r30-windows.zip",
                    727_980_788,
                    "9bf167a1985fa7d4a036186b78f702eab9179408",
                ),
                Host::Macos => (
                    "https://dl.google.com/android/repository/android-ndk-r30-darwin.zip",
                    974_984_488,
                    "c060be96767eefbb8e0a27796d6f43115fc1a0c4",
                ),
                Host::Linux => (
                    "https://dl.google.com/android/repository/android-ndk-r30-linux.zip",
                    738_633_529,
                    "5107f898313790e449e87eee2183d9a20602dee9",
                ),
            };
            Ok(Spec {
                version: NDK_VERSION,
                url,
                size,
                checksum: Checksum::Sha1(checksum),
                layout: Layout::StripRoot,
            })
        }
        Component::D3d12 => {
            if host != Host::Windows {
                return Err(Error::UnsupportedComponent(component.name()));
            }
            Ok(Spec {
                version: D3D12_VERSION,
                url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.621.0/microsoft.direct3d.d3d12.1.621.0.nupkg",
                size: 35_577_910,
                checksum: Checksum::Sha256(
                    "560fb6b1904812529fb505a71840674ec1f34bbe48fba47729170370cdaf0141",
                ),
                layout: Layout::Selected(D3D12_ENTRIES),
            })
        }
        Component::Dxc => {
            if host != Host::Windows {
                return Err(Error::UnsupportedComponent(component.name()));
            }
            Ok(Spec {
                version: DXC_VERSION,
                url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.dxc/1.10.2611.19/microsoft.direct3d.dxc.1.10.2611.19.nupkg",
                size: 53_828_272,
                checksum: Checksum::Sha256(
                    "df55c8830e00dbda9b43331bc9fded0c48f9429f5ca1a5349d8b5aac4bb22a9d",
                ),
                layout: Layout::Selected(DXC_ENTRIES),
            })
        }
    }
}
