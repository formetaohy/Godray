use lampas_shader::dxil::reflect;
use lampas_shader::reflect::ShaderStage;

const COMPUTE: &[u8] = include_bytes!("fixtures/sm610_compute.dxil");
const LIBRARY: &[u8] = include_bytes!("fixtures/sm610_library.dxil");

#[test]
fn sm610_compute_reflects_shader_model_group_shared_and_wave_intrinsics() {
    let (_, metadata) = reflect::dxil_metadata(COMPUTE)
        .expect("metadata parses")
        .expect("DXIL metadata present");
    assert_eq!(metadata.shader_model_version, (6, 10));
    assert_eq!(metadata.entry_properties.len(), 1);
    assert_eq!(metadata.entry_properties[0].name, "main");
    assert_eq!(metadata.entry_properties[0].group_shared_limit, Some(65536));
    assert_eq!(metadata.entry_properties[0].num_threads, Some([64, 1, 1]));
    assert!(metadata.features.contains(&"groupWaveIndex".to_owned()));
    assert!(metadata.features.contains(&"groupWaveCount".to_owned()));

    let reflection = reflect::reflection(COMPUTE)
        .expect("reflection parses")
        .expect("reflection present");
    assert_eq!(reflection.shader_model, Some((6, 10)));
    let entry = reflection
        .entries
        .iter()
        .find(|entry| entry.name == "main")
        .expect("compute entry");
    assert_eq!(entry.group_shared_limit, Some(65536));
    assert_eq!(entry.group_shared_bytes, Some(65536));
    assert!(reflection.features.contains(&"groupWaveIndex".to_owned()));
    assert!(reflection.features.contains(&"groupWaveCount".to_owned()));
}

#[test]
fn sm610_library_reflects_raytracing_intrinsics_and_group_shared_bytes() {
    let (_, metadata) = reflect::dxil_metadata(LIBRARY)
        .expect("metadata parses")
        .expect("DXIL metadata present");
    assert_eq!(metadata.shader_model_version, (6, 10));
    assert!(
        metadata
            .features
            .contains(&"triangleObjectPositions".to_owned())
    );
    assert!(metadata.features.contains(&"clusterID".to_owned()));
    for feature in [
        "rayQueryCandidateTriangleObjectPositions",
        "rayQueryCommittedTriangleObjectPositions",
        "rayQueryCandidateClusterID",
        "rayQueryCommittedClusterID",
    ] {
        assert!(
            metadata.features.contains(&feature.to_owned()),
            "{:?}",
            metadata.features
        );
    }
    let reflection = reflect::library_reflection(LIBRARY, ShaderStage::Compute)
        .expect("library reflection parses")
        .expect("library reflection present");
    assert_eq!(reflection.reflection.shader_model, Some((6, 10)));
    let closest = reflection
        .reflection
        .entries
        .iter()
        .find(|entry| entry.name == "closest")
        .expect("closest hit entry");
    assert_eq!(closest.group_shared_bytes, None);
}
