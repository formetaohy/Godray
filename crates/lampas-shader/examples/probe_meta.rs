use lampas_shader::dxil::reflect::dxil_metadata;
use lampas_shader::dxil::signature::mesh_state;

fn main() {
    let code = include_bytes!("../tests/fixtures/ms65.dxil");
    println!("mesh_state {:?}", mesh_state(code));
    if let Ok(Some((module, _))) = dxil_metadata(code) {
        let named = module.named("dx.entryPoints");
        println!("named dx.entryPoints {:?}", named);
        for tuple in &named {
            println!("tuple {tuple} node {:?}", module.md_node(u64::from(*tuple)));
        }
        let fields = module.md_node(43).unwrap();
        println!("entry43 fields {:?}", fields);
        let props = module.md_node(fields[4]).unwrap();
        println!("props {:?}", props);
        for op in &props {
            println!("op {op} int {:?}", module.md_int(*op));
        }
        let state = module.md_node(props[1]).unwrap();
        println!("msstate node {:?}", state);
        for op in &state {
            println!("state op {op} int {:?}", module.md_int(*op));
        }
        let threads = module.md_node(state[0]).unwrap();
        println!("threads {:?}", threads);
        for op in &threads {
            println!("thread op {op} int {:?}", module.md_int(*op));
        }
    }
}
