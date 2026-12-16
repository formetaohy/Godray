use lampas_shader::dxil::reflect;

#[test]
fn dxc_workgraph_node_entry_attributes() {
    let code = include_bytes!("fixtures/node_lib68.dxil");
    let Some((module, metadata)) = reflect::dxil_metadata(code).expect("parse") else {
        panic!("work graph library carries no metadata");
    };
    println!("constants {:?}", module.constants);
    println!("values {:?}", module.values);
    println!("types {:?}", module.types);
    assert_eq!(metadata.validator, (1, 9));
    assert_eq!(metadata.shader_model, "lib");
    assert_eq!(metadata.nodes.len(), 1);
    let node = &metadata.nodes[0];
    assert_eq!(node.entry, "main");
    assert_eq!(node.launch_type, 1, "broadcasting launch type");
    assert_eq!(node.dispatch_grid, [2, 1, 1]);
    assert_eq!(node.inputs.len(), 1);
    let input = &node.inputs[0];
    assert_eq!(input.record_alignment, 4);
    assert_ne!(input.flags, 0);
    assert!(node.outputs.is_empty());
}
