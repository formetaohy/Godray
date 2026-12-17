use lampas_core::binary::Writer;
use lampas_core::{Architecture, CaptureEnvironment, OperatingSystem};
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};

fn fixture(name: &str, environment: Option<&CaptureEnvironment>) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "lampas-format-environment-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let target = SpoolTarget::beside(&path);
    let mut objects = ChunkSpool::new(&target);
    if let Some(environment) = environment {
        let mut writer = Writer::new();
        environment.encode(&mut writer).unwrap();
        objects
            .push(
                ids::CAPTURE_ENVIRONMENT,
                Category::Metadata,
                &writer.finish(),
            )
            .unwrap();
    }
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let frames = ChunkSpool::new(&target);
    lampas_format::write(
        &path,
        lampas_core::GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
    path
}

#[test]
fn raw_file_reads_the_captured_environment_record() {
    let environment = CaptureEnvironment {
        os: OperatingSystem::Android,
        architecture: Architecture::AArch64,
        machine: None,
        device: Some(lampas_core::DeviceIdentity {
            serial: None,
            model: "ASUS_AI2205_B".to_owned(),
            build: "asan/CN_AI2205/ASUS_AI2205:13/build:user/release-keys".to_owned(),
            soc: "SM8550".to_owned(),
        }),
    };
    let path = fixture("present", Some(&environment));
    let mut file = lampas_format::RawFile::open(&path).unwrap();
    assert_eq!(file.capture_environment().unwrap(), environment);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn raw_file_rejects_captures_without_an_environment_record() {
    let path = fixture("absent", None);
    let mut file = lampas_format::RawFile::open(&path).unwrap();
    assert!(matches!(
        file.capture_environment(),
        Err(lampas_format::Error::MissingEnvironment)
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
