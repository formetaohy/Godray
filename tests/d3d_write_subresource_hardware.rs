#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use lampas_model::ContentStage;
use lampas_model::direct3d as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-d3d-write-hardware-{name}-{}",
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
    reason.contains("unsupported")
        || reason.contains("device:")
        || reason.contains("probe error:")
        || reason.contains("dxgi factory")
        || reason.contains("not running")
}

fn find_texture(
    capture: &lampas_direct3d::file::Capture,
    predicate: impl Fn(&md::ResourceDesc, &md::TextureDesc) -> bool,
) -> Option<lampas_core::ObjectId> {
    capture.resources.iter().find_map(|(id, entry)| {
        let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
            return None;
        };
        predicate(&entry.resource, texture).then_some(*id)
    })
}

fn apply_box(
    desc: &md::ResourceDesc,
    base: &mut [u8],
    subresource: u32,
    bounds: &md::Box3D,
    data: &[u8],
) {
    let layout = lampas_direct3d::subresource::layout(desc, subresource).unwrap();
    let region = layout.region(Some(bounds)).unwrap().unwrap();
    let expected = layout.row_bytes as usize * layout.rows as usize * layout.depth as usize;
    assert_eq!(
        data.len(),
        region.row_bytes as usize * region.rows as usize * region.depth as usize
    );
    assert!(expected > 0);
    for slice in 0..region.depth {
        let target_slice = region.block_origin[2] + slice;
        for row in 0..region.rows {
            let target_row = region.block_origin[1] + row;
            let column_bytes = region.block_origin[0] * layout.element_bytes;
            let destination = ((target_slice * layout.rows + target_row) * layout.row_bytes
                + column_bytes) as usize;
            let source = ((slice * region.rows + row) * region.row_bytes) as usize;
            base[destination..destination + region.row_bytes as usize]
                .copy_from_slice(&data[source..source + region.row_bytes as usize]);
        }
    }
}

#[test]
fn write_to_subresource_capture_and_replay_hardware() {
    let directory = TempDir::new("subresource");
    let registry = directory.path().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let probe = PathBuf::from(env!("CARGO_BIN_EXE_lampas_d3d12_write_probe"));
    let target = match launch(&registry, "write-subresource", &probe) {
        Ok(target) => target,
        Err(reason) if skip(&reason) => {
            eprintln!("skipping Direct3D 12 WriteToSubresource hardware test: {reason}");
            return;
        }
        Err(reason) => panic!("write probe launch failed: {reason}"),
    };
    let capture_path = directory.path().join("write.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    let output = lampas(
        &registry,
        &[
            "capture",
            "--target",
            &target.name,
            "--frames",
            "2",
            "--timeout",
            "30",
            "--out",
            &capture_arg,
        ],
    );
    if !output.status.success() {
        let reason = format!(
            "capture failed:\nstdout:{}\nstderr:{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        if skip(&reason) {
            eprintln!("skipping Direct3D 12 WriteToSubresource hardware test: {reason}");
            return;
        }
        panic!("write probe capture failed: {reason}");
    }
    let capture =
        lampas_direct3d::file::Capture::load(&capture_path, lampas_format::Verification::Complete)
            .unwrap_or_else(|error| panic!("write capture load failed: {error}"));
    let bc_id = find_texture(&capture, |_, texture| {
        texture.format == 71 && texture.width == 8 && texture.height == 8
    })
    .expect("capture holds the BC1 texture");
    let nv12_id = find_texture(&capture, |_, texture| {
        texture.format == 103 && texture.width == 8 && texture.height == 8
    })
    .expect("capture holds the NV12 texture");
    let depth_id = find_texture(&capture, |desc, texture| {
        texture.format == 45
            && texture.width == 8
            && texture.height == 8
            && desc.flags & md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL != 0
    })
    .expect("capture holds the depth-stencil texture");
    let swizzle_id = find_texture(&capture, |_, texture| {
        texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
    });
    let partial_id = find_texture(&capture, |_, texture| {
        texture.format == 28
            && texture.width == 16
            && texture.height == 16
            && texture.mip_levels == 3
    })
    .expect("capture holds the mipmapped partial texture");
    let frames: Vec<u32> = capture.frame_indices().into_iter().take(2).collect();
    assert_eq!(frames.len(), 2, "capture must hold two frames");

    let bc_desc = capture.resources[&bc_id].resource.clone();
    let nv12_desc = capture.resources[&nv12_id].resource.clone();
    let depth_desc = capture.resources[&depth_id].resource.clone();
    let bc_size = {
        let layout = lampas_direct3d::subresource::layout(&bc_desc, 0).unwrap();
        layout.row_bytes as usize * layout.rows as usize * layout.depth as usize
    };
    let nv12_size: usize = (0..2)
        .map(|subresource| {
            let layout = lampas_direct3d::subresource::layout(&nv12_desc, subresource).unwrap();
            layout.row_bytes as usize * layout.rows as usize * layout.depth as usize
        })
        .sum();
    let depth_size: usize = (0..2)
        .map(|subresource| {
            let layout = lampas_direct3d::subresource::layout(&depth_desc, subresource).unwrap();
            layout.row_bytes as usize * layout.rows as usize * layout.depth as usize
        })
        .sum();
    assert_eq!(bc_size, 32);
    assert_eq!(nv12_size, 96);
    assert_eq!(depth_size, 320);

    let mut previous_depth_end: Option<Vec<u8>> = None;
    let mut previous_partial_end: Option<Vec<u8>> = None;
    for &frame in &frames {
        let frame_entry = capture.frames.get(&frame).expect("captured frame exists");
        let writes = |resource| -> Vec<&md::Submission> {
            frame_entry
                .submissions
                .iter()
                .filter(|submission| {
                    matches!(
                        submission,
                        md::Submission::HostTextureWrite { resource: id, .. } if *id == resource
                    )
                })
                .collect()
        };

        let bc_writes = writes(bc_id);
        assert_eq!(bc_writes.len(), 1, "frame {frame} BC1 subbox write count");
        let md::Submission::HostTextureWrite {
            subresource,
            destination_box,
            row_pitch,
            depth_pitch,
            data,
            ..
        } = bc_writes[0]
        else {
            unreachable!();
        };
        assert_eq!(*subresource, 0);
        let bc_box = (*destination_box).expect("BC1 subbox box");
        assert_eq!(
            (
                bc_box.left,
                bc_box.top,
                bc_box.front,
                bc_box.right,
                bc_box.bottom,
                bc_box.back
            ),
            (4, 4, 0, 8, 8, 1)
        );
        assert_eq!((*row_pitch, *depth_pitch, data.len()), (8, 8, 8));
        let bc_start = capture.content(frame, bc_id, ContentStage::Start).unwrap();
        let bc_end = capture.content(frame, bc_id, ContentStage::End).unwrap();
        assert_eq!(bc_start.len(), bc_size);
        assert_eq!(bc_end.len(), bc_size);
        let mut expected = bc_start.to_vec();
        apply_box(&bc_desc, &mut expected, 0, &bc_box, data);
        assert_eq!(bc_end, expected, "frame {frame} BC1 end content");

        let nv12_writes = writes(nv12_id);
        assert_eq!(nv12_writes.len(), 2, "frame {frame} NV12 plane write count");
        let mut nv12_start = capture
            .content(frame, nv12_id, ContentStage::Start)
            .unwrap()
            .to_vec();
        let nv12_end = capture.content(frame, nv12_id, ContentStage::End).unwrap();
        assert_eq!(nv12_start.len(), nv12_size);
        assert_eq!(nv12_end.len(), nv12_size);
        let plane0_size = {
            let layout = lampas_direct3d::subresource::layout(&nv12_desc, 0).unwrap();
            layout.row_bytes as usize * layout.rows as usize * layout.depth as usize
        };
        for write in &nv12_writes {
            let md::Submission::HostTextureWrite {
                subresource,
                destination_box,
                row_pitch,
                depth_pitch,
                data,
                ..
            } = write
            else {
                unreachable!();
            };
            match *subresource {
                0 => {
                    let bounds = (*destination_box).expect("NV12 luma box");
                    assert_eq!(
                        (
                            bounds.left,
                            bounds.top,
                            bounds.front,
                            bounds.right,
                            bounds.bottom,
                            bounds.back
                        ),
                        (2, 2, 0, 6, 6, 1)
                    );
                    assert_eq!((*row_pitch, *depth_pitch, data.len()), (4, 16, 16));
                    apply_box(&nv12_desc, &mut nv12_start, 0, &bounds, data);
                }
                1 => {
                    let bounds = (*destination_box).expect("NV12 chroma box");
                    assert_eq!(
                        (
                            bounds.left,
                            bounds.top,
                            bounds.front,
                            bounds.right,
                            bounds.bottom,
                            bounds.back
                        ),
                        (1, 1, 0, 3, 3, 1)
                    );
                    assert_eq!((*row_pitch, *depth_pitch, data.len()), (4, 8, 8));
                    let mut plane = nv12_start[plane0_size..].to_vec();
                    apply_box(&nv12_desc, &mut plane, 1, &bounds, data);
                    nv12_start[plane0_size..].copy_from_slice(&plane);
                }
                other => panic!("unexpected NV12 subresource {other}"),
            }
        }
        assert_eq!(
            nv12_end,
            nv12_start.as_slice(),
            "frame {frame} NV12 end content"
        );

        assert!(
            writes(depth_id).is_empty(),
            "depth-stencil resources reject WriteToSubresource"
        );
        let depth_start = capture
            .content(frame, depth_id, ContentStage::Start)
            .unwrap();
        let depth_end = capture.content(frame, depth_id, ContentStage::End).unwrap();
        assert_eq!(depth_start.len(), depth_size);
        assert_eq!(depth_end.len(), depth_size);
        assert_ne!(depth_start, depth_end, "frame {frame} depth-stencil clear");
        if let Some(previous) = &previous_depth_end {
            assert_eq!(depth_start, previous.as_slice());
        }
        previous_depth_end = Some(depth_end.to_vec());

        if let Some(swizzle_id) = swizzle_id {
            let swizzle_writes = writes(swizzle_id);
            assert_eq!(
                swizzle_writes.len(),
                1,
                "frame {frame} standard swizzle WriteToSubresource must not duplicate the mapped write"
            );
            let md::Submission::HostTextureWrite {
                subresource,
                destination_box,
                row_pitch,
                depth_pitch,
                data,
                ..
            } = swizzle_writes[0]
            else {
                unreachable!();
            };
            assert_eq!(*subresource, 0);
            let bounds = (*destination_box).expect("standard swizzle subbox");
            assert_eq!(
                (
                    bounds.left,
                    bounds.top,
                    bounds.front,
                    bounds.right,
                    bounds.bottom,
                    bounds.back
                ),
                (8, 8, 0, 24, 16, 1)
            );
            assert_eq!((*row_pitch, *depth_pitch, data.len()), (64, 512, 512));
            let swizzle_desc = capture.resources[&swizzle_id].resource.clone();
            let start = capture
                .content(frame, swizzle_id, ContentStage::Start)
                .unwrap();
            let end = capture
                .content(frame, swizzle_id, ContentStage::End)
                .unwrap();
            assert_eq!(start.len(), 64 * 64 * 4);
            assert_eq!(end.len(), 64 * 64 * 4);
            let mut expected = start.to_vec();
            apply_box(&swizzle_desc, &mut expected, 0, &bounds, data);
            assert_eq!(
                end, expected,
                "frame {frame} standard swizzle end content must include WriteToSubresource"
            );
        }

        let partial_writes = writes(partial_id);
        assert_eq!(
            partial_writes.len(),
            1,
            "frame {frame} partial texture subresource write count"
        );
        let md::Submission::HostTextureWrite {
            subresource,
            destination_box,
            row_pitch,
            depth_pitch,
            data,
            ..
        } = partial_writes[0]
        else {
            unreachable!();
        };
        assert_eq!(*subresource, 0);
        assert!(destination_box.is_none());
        assert_eq!((*row_pitch, *depth_pitch, data.len()), (64, 1024, 1024));
        let partial_start = capture
            .content(frame, partial_id, ContentStage::Start)
            .unwrap();
        let partial_end = capture
            .content(frame, partial_id, ContentStage::End)
            .unwrap();
        assert_eq!(partial_start.len(), 1344);
        assert_eq!(partial_end.len(), 1344);
        assert_eq!(&partial_end[..1024], data.as_slice());
        assert_eq!(&partial_end[1024..], &partial_start[1024..]);
        if let Some(previous) = &previous_partial_end {
            assert_eq!(
                partial_start, previous,
                "frame {frame} partial texture start content must follow the previous frame"
            );
        }
        previous_partial_end = Some(partial_end.to_vec());
        if frame == frames[1] {
            assert!(
                capture
                    .content_part_reuses
                    .contains_key(&(frame, partial_id, ContentStage::End)),
                "frame {frame} partial texture end must reuse unchanged subresources"
            );
        }
    }

    let replay = lampas(&registry, &["replay", &capture_arg]);
    let stdout = text(&replay.stdout);
    let stderr = text(&replay.stderr);
    assert!(
        replay.status.success(),
        "write replay failed:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        stdout.contains("compare identical"),
        "write replay is not identical:\nstdout:{stdout}\nstderr:{stderr}"
    );
    assert!(
        !stdout.contains("compare unproven") && !stdout.contains("unordered"),
        "write replay left unordered accesses:\n{stdout}"
    );
    let validated = lampas(&registry, &["replay", &capture_arg, "--validate"]);
    assert!(
        validated.status.success(),
        "validated write replay failed:\nstdout:{}\nstderr:{}",
        text(&validated.stdout),
        text(&validated.stderr)
    );

    let frame = frames[0];
    let frame_arg = frame.to_string();
    let raw = directory.path().join("bc-end.raw");
    let raw_arg = raw.to_string_lossy().into_owned();
    let resource_arg = bc_id.raw().to_string();
    let content = lampas(
        &registry,
        &[
            "content",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &resource_arg,
            "--stage",
            "end",
            "--out",
            &raw_arg,
            "--force",
        ],
    );
    assert!(
        content.status.success(),
        "content export failed:\nstdout:{}\nstderr:{}",
        text(&content.stdout),
        text(&content.stderr)
    );
    let exported = std::fs::read(&raw).expect("exported content file");
    assert_eq!(
        exported.as_slice(),
        capture.content(frame, bc_id, ContentStage::End).unwrap(),
        "exported BC1 content must match captured end content"
    );
    let stats = lampas(
        &registry,
        &[
            "stats",
            &capture_arg,
            "--frame",
            &frame_arg,
            "--resource",
            &resource_arg,
            "--stage",
            "end",
        ],
    );
    assert!(
        stats.status.success(),
        "content stats failed:\nstdout:{}\nstderr:{}",
        text(&stats.stdout),
        text(&stats.stderr)
    );
    assert!(!stats.stdout.is_empty(), "content stats output is empty");
}
