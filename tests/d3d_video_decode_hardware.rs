#![cfg(target_os = "windows")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-video-decode-hardware-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn lampas(registry: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_TARGET_DIR", registry)
        .output()
        .unwrap()
}

struct Target {
    registry: PathBuf,
    name: String,
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = lampas(
            &self.registry,
            &["stop", "--target", &self.name, "--timeout", "5"],
        );
    }
}

fn output_log(registry: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(registry.join(name).join("output.log")).ok()
}

fn launch(registry: &Path, name: &str, probe: &Path) -> Result<Target, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(["launch", "--name", name, "--apis", "direct3d", "--"])
        .arg(probe)
        .env("LAMPAS_TARGET_DIR", registry)
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!(
            "launch failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        ));
    }
    let target = Target {
        registry: registry.to_path_buf(),
        name: name.to_owned(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let output = lampas(registry, &["targets"]);
        if text(&output.stdout).contains(name) {
            return Ok(target);
        }
        if let Some(log) = output_log(registry, name)
            && let Some(line) = log.lines().find(|line| line.contains("probe error:"))
        {
            return Err(line.to_owned());
        }
        if Instant::now() >= deadline {
            let log = output_log(registry, name).unwrap_or_default();
            panic!("target {name} never appeared in the registry:\n{log}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip(reason: &str) -> bool {
    reason.contains("video decode unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

struct DecodeFrame {
    frame: u32,
    output_texture: ObjectId,
    input_references: Vec<ObjectId>,
    picture: Vec<u8>,
}

#[test]
fn video_decode_reference_only_capture_and_replay_hardware() {
    let directory = TempDir::new("decode");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_video_decode_probe"));
    let target = match launch(&registry, "video-decode", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 video decode hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("video decode probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("video.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "4",
            "--timeout",
            "30",
            "--out",
            &capture_arg,
        ],
    );
    if !output.status.success() {
        let mut reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        if let Some(log) = output_log(&registry, &target.name) {
            reason.push('\n');
            reason.push_str(&log);
        }
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 video decode hardware test: {reason}");
            return;
        }
        panic!("video decode capture failed: {reason}");
    }
    let probe_log = output_log(&registry, &target.name).unwrap_or_default();
    let standard_swizzle = probe_log
        .lines()
        .any(|line| line.contains("standard_swizzle true"));
    assert!(
        probe_log.lines().any(|line| line.contains("probe adapter")),
        "probe adapter line is missing from output log:\n{probe_log}"
    );

    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("video decode capture load failed: {error}"));
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(4).collect();
    assert_eq!(frames.len(), 4, "capture must hold four frames");

    let expected_layout = if standard_swizzle {
        md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
    } else {
        0
    };
    let reference_ids: BTreeSet<ObjectId> = capture
        .resources
        .iter()
        .filter_map(|(id, entry)| {
            let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
                return None;
            };
            if entry.resource.flags & 0x40 == 0 {
                return None;
            }
            assert_ne!(
                entry.resource.flags & 0x08,
                0,
                "video reference-only texture {id} must keep DENY_SHADER_RESOURCE"
            );
            assert_eq!(
                texture.layout, expected_layout,
                "video reference-only texture {id} layout must follow probe standard swizzle capability"
            );
            assert_eq!(texture.width, 64);
            assert_eq!(texture.height, 64);
            Some(*id)
        })
        .collect();
    assert_eq!(
        reference_ids.len(),
        17,
        "probe must create seventeen video reference-only textures"
    );
    let warning_count = capture
        .warnings
        .iter()
        .filter(|warning| warning.contains("video reference-only resource"))
        .count();
    assert!(
        warning_count >= reference_ids.len(),
        "capture must warn that reference-only resource content is not captured:\n{:#?}",
        capture.warnings
    );
    for &frame in &frames {
        for &id in &reference_ids {
            assert!(
                capture.content(frame, id, ContentStage::Start).is_none(),
                "reference-only texture {id} must not record start content"
            );
            assert!(
                capture.content(frame, id, ContentStage::End).is_none(),
                "reference-only texture {id} must not record end content"
            );
        }
    }

    let mut decodes = Vec::new();
    let mut writes: BTreeMap<u32, BTreeSet<ObjectId>> = BTreeMap::new();
    for &frame in &frames {
        let entry = capture.frames.get(&frame).expect("captured frame exists");
        for submission in &entry.submissions {
            let md::Submission::Execute { commands, .. } = submission else {
                continue;
            };
            for command in commands {
                let md::Command::VideoDecodeFrame { output, input, .. } = command else {
                    continue;
                };
                assert!(
                    output.conversion.enable,
                    "probe decode must enable conversion output"
                );
                let output_texture = output
                    .texture
                    .expect("decode command records the converted output texture");
                let native_texture = output
                    .conversion
                    .reference_texture
                    .expect("decode command records the native reference texture");
                assert!(
                    reference_ids.contains(&native_texture),
                    "decode native output must be a video reference-only texture"
                );
                let input_references: Vec<ObjectId> = input
                    .reference_frames
                    .iter()
                    .filter_map(|reference| reference.texture)
                    .collect();
                assert!(
                    input_references.contains(&native_texture),
                    "decode reference inputs must include the native reference texture"
                );
                let picture = input
                    .frame_arguments
                    .first()
                    .expect("decode records picture parameters")
                    .data
                    .clone();
                assert_eq!(
                    picture.len(),
                    1040,
                    "H.264 picture parameters have fixed size"
                );
                writes
                    .entry(frame)
                    .or_default()
                    .extend([output_texture, native_texture]);
                decodes.push(DecodeFrame {
                    frame,
                    output_texture,
                    input_references,
                    picture,
                });
            }
        }
    }
    assert_eq!(
        decodes.len(),
        frames.len(),
        "each captured frame must contain one video decode command"
    );
    let mut exercised = None;
    for (position, decode) in decodes.iter().enumerate() {
        if decode.picture[4] == 0 || position == 0 {
            continue;
        }
        let previous = frames[position - 1];
        let previous_writes = writes
            .get(&previous)
            .expect("previous captured frame records decode writes");
        let dependency = decode
            .input_references
            .iter()
            .find(|id| reference_ids.contains(id) && previous_writes.contains(id));
        if dependency.is_none() {
            continue;
        }
        let end = capture
            .content(decode.frame, decode.output_texture, ContentStage::End)
            .expect("decoded output texture end content is captured");
        assert_eq!(end.len(), 64 * 64 * 3 / 2);
        assert!(
            end.iter().any(|byte| *byte != 0),
            "decoded P-frame output texture content must not be empty"
        );
        exercised = Some(decode.frame);
        break;
    }
    assert!(
        exercised.is_some(),
        "four alternating IDR and P frames must include a P frame whose reference frame was decoded earlier in the capture window"
    );

    let replay_frames: Vec<u32> = frames
        .iter()
        .enumerate()
        .filter_map(|(position, &frame)| {
            if position > 0 {
                return Some(frame);
            }
            decodes
                .iter()
                .find(|decode| decode.frame == frame)
                .is_some_and(|decode| decode.picture[4] == 0)
                .then_some(frame)
        })
        .collect();
    assert!(
        !replay_frames.is_empty(),
        "capture must contain replayable frames after the first frame"
    );
    for frame in replay_frames {
        let frame_arg = frame.to_string();
        let replay = lampas(
            &registry,
            &["replay", &capture_arg, "--frame", &frame_arg, "--validate"],
        );
        let stdout = text(&replay.stdout);
        let stderr = text(&replay.stderr);
        assert!(
            replay.status.success(),
            "video decode replay failed for frame {frame}:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(
            stdout.contains("compare identical"),
            "video decode replay is not identical for frame {frame}:\nstdout:{stdout}\nstderr:{stderr}"
        );
        assert!(
            stdout.contains("validation errors 0"),
            "video decode replay raised validation errors for frame {frame}:\nstdout:{stdout}\nstderr:{stderr}"
        );
    }
}
