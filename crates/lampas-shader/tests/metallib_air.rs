use lampas_shader::metallib::air;
use lampas_shader::metallib::container::Library;
use lampas_shader::metallib::fixture;

#[test]
fn sample_kernel_disassembles() {
    let bitcode = air::bitwrite::sample_kernel();
    let text = air::disassemble(&bitcode).expect("sample bitcode disassembles");
    assert!(text.contains("define void @main"), "{text}");
    assert!(text.contains("target triple"), "{text}");
    assert!(text.contains("load"), "{text}");
    assert!(text.contains("store"), "{text}");
    assert!(text.contains("ret void"), "{text}");
    assert!(
        text.contains("attributes #0 = { nounwind noinline }"),
        "{text}"
    );
    assert!(text.contains("define void @main(ptr align(64)"), "{text}");
}

#[test]
fn metallib_bitcode_roundtrip() {
    let bitcode = air::bitwrite::sample_kernel();
    let library = fixture::library_with_bitcode(&[fixture::FixtureFunctionBitcode {
        name: "main".to_owned(),
        program: 2,
        reflection: None,
        bitcode: Some(bitcode.clone()),
    }]);
    let parsed = Library::parse(&library).expect("library parses");
    let function = parsed
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main is present");
    let extracted = function.bitcode.as_ref().expect("bitcode is extracted");
    assert_eq!(extracted, &bitcode);
    let text = air::disassemble(extracted).expect("embedded bitcode disassembles");
    assert!(text.contains("define void @main"), "{text}");
}
