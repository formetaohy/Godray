use lampas_core::binary::{Reader, Writer};
use lampas_core::{Architecture, CaptureEnvironment, DeviceIdentity, OperatingSystem};

#[test]
fn environment_round_trip_preserves_platform_and_device_identity() {
    let environment = CaptureEnvironment {
        os: OperatingSystem::Android,
        architecture: Architecture::AArch64,
        machine: None,
        device: Some(DeviceIdentity {
            serial: Some("R4AIOC288602PT6".to_owned()),
            model: "ASUS_AI2205_B".to_owned(),
            build: "asus/CN_AI2205/ASUS_AI2205:13/build:user/release-keys".to_owned(),
            soc: "SM8550".to_owned(),
        }),
    };
    let mut writer = Writer::new();
    environment.encode(&mut writer).unwrap();
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert_eq!(
        CaptureEnvironment::decode(&mut reader).unwrap(),
        environment
    );
    reader.finish().unwrap();

    let desktop = CaptureEnvironment {
        os: OperatingSystem::Windows,
        architecture: Architecture::X86_64,
        machine: Some("workstation".to_owned()),
        device: None,
    };
    let mut writer = Writer::new();
    desktop.encode(&mut writer).unwrap();
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert_eq!(CaptureEnvironment::decode(&mut reader).unwrap(), desktop);
    reader.finish().unwrap();
}

#[test]
fn environment_decode_rejects_unknown_versions_and_discriminants() {
    let mut reader = Reader::new(&[2, 0, 0, 0]);
    assert!(CaptureEnvironment::decode(&mut reader).is_err());
    let mut reader = Reader::new(&[1, 9, 0, 0]);
    assert!(CaptureEnvironment::decode(&mut reader).is_err());
    let mut reader = Reader::new(&[1, 0, 9, 0]);
    assert!(CaptureEnvironment::decode(&mut reader).is_err());
}

#[test]
fn current_environment_names_the_running_platform() {
    let environment = CaptureEnvironment::current();
    assert_eq!(
        environment.os.name(),
        match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            "android" => "Android",
            other => panic!("unexpected test os {other}"),
        }
    );
    assert!(
        CaptureEnvironment::decode(&mut Reader::new(&{
            let mut writer = Writer::new();
            environment.encode(&mut writer).unwrap();
            writer.finish()
        }))
        .is_ok()
    );
}
