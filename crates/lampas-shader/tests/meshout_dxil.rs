use lampas_shader::dxil::meshout::{OutputMapping, instrument_output};
use lampas_shader::interface::ScalarKind;
use lampas_shader::meshout::LeafKind;

const VERTEX_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  %1 = call i32 @dx.op.loadInput.i32(i32 4, i32 2, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %2 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %3 = call float @dx.op.loadInput.f32(i32 4, i32 1, i32 0, i8 1, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %4 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %5 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 1, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %6 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 2, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %4)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 1, float %5)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 2, float %6)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 3, float 1.000000e+00)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 0, float %2)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 1, i32 0, i8 1, float %3)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 2, i32 0, i8 0, i32 %1)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  ret void
}

; Function Attrs: nounwind readnone
declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind readnone
declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #1

; Function Attrs: nounwind
declare void @dx.op.storeOutput.i32(i32, i32, i32, i8, i32) #1

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.viewIdState = !{!4}
!dx.entryPoints = !{!5}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{i32 1, i32 9}
!3 = !{!"vs", i32 6, i32 0}
!4 = !{[11 x i32] [i32 9, i32 9, i32 1, i32 2, i32 4, i32 0, i32 16, i32 32, i32 0, i32 0, i32 256]}
!5 = !{void ()* @main, !"main", !6, null, null}
!6 = !{!7, !15, null}
!7 = !{!8, !11, !13}
!8 = !{i32 0, !"POSITION", i8 9, i8 0, !9, i8 0, i32 1, i8 3, i32 0, i8 0, !10}
!9 = !{i32 0}
!10 = !{i32 3, i32 7}
!11 = !{i32 1, !"TEXCOORD", i8 9, i8 0, !9, i8 0, i32 1, i8 2, i32 1, i8 0, !12}
!12 = !{i32 3, i32 3}
!13 = !{i32 2, !"SV_VertexID", i8 5, i8 1, !9, i8 0, i32 1, i8 1, i32 2, i8 0, !14}
!14 = !{i32 3, i32 1}
!15 = !{!16, !18, !19}
!16 = !{i32 0, !"SV_Position", i8 9, i8 3, !9, i8 4, i32 1, i8 4, i32 0, i8 0, !17}
!17 = !{i32 3, i32 15}
!18 = !{i32 1, !"TEXCOORD", i8 9, i8 0, !9, i8 2, i32 1, i8 2, i32 1, i8 0, !12}
!19 = !{i32 2, !"COLOR", i8 5, i8 0, !9, i8 1, i32 1, i8 1, i32 2, i8 0, !14}"##;

fn mapping() -> OutputMapping {
    OutputMapping {
        span: 3,
        vertex_base: 5,
        instance_base: 7,
    }
}

#[test]
fn parses_output_signature_rows_and_types() {
    let result = instrument_output(VERTEX_IR, mapping(), 0).expect("instrumented");
    let slots = &result.output.slot;
    assert_eq!(slots.len(), 3);
    let position = &slots[0];
    assert_eq!(position.name, "SV_Position");
    assert_eq!(position.scalar.kind, ScalarKind::Float);
    assert_eq!(position.column_count, 4);
    assert_eq!(position.row, 0);
    assert!(position.built_in().is_some());
    let texcoord = &slots[1];
    assert_eq!(texcoord.name, "TEXCOORD");
    assert_eq!(texcoord.column_count, 2);
    assert_eq!(texcoord.start_column, 0);
    let color = &slots[2];
    assert_eq!(color.scalar.kind, ScalarKind::UnsignedInt);
    assert_eq!(color.column_count, 1);
}

#[test]
fn instrumentation_injects_uav_writes_for_each_component() {
    let result = instrument_output(VERTEX_IR, mapping(), 0).expect("instrumented");
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(
        stores, 7,
        "four position + two texcoord + one color words: {stores}"
    );
    assert!(
        result
            .ir
            .contains("%mo.vid = call i32 @dx.op.loadInput.i32")
    );
    assert!(result.ir.contains("sub i32 %mo.vid, 5"));
    assert!(result.ir.contains("mul i32 %mo.irel, 3"));
    assert!(result.ir.contains("mul i32 %mo.slot, "));
    assert!(result.ir.contains("bitcast float"));
    let position = result
        .output
        .slot
        .iter()
        .find(|slot| slot.name == "SV_Position")
        .unwrap();
    let texcoord = result
        .output
        .slot
        .iter()
        .find(|slot| slot.name == "TEXCOORD")
        .unwrap();
    let color = result
        .output
        .slot
        .iter()
        .find(|slot| slot.name == "COLOR")
        .unwrap();
    assert_eq!(position.offset, 0);
    assert_eq!(texcoord.offset, 16);
    assert_eq!(color.offset, 24);
    assert_eq!(result.output.stride, 32);
    match position.leaf {
        LeafKind::Vector { count, .. } => assert_eq!(count, 4),
        other => panic!("expected vector leaf, got {other:?}"),
    }
}

#[test]
fn rejects_pixel_shaders_and_missing_outputs() {
    let pixel = VERTEX_IR.replace("!\"vs\"", "!\"ps\"");
    let error = instrument_output(&pixel, mapping(), 0).expect_err("pixel rejected");
    assert!(matches!(error, lampas_shader::Error::DxilUnsupported(_)));
    let outputless = VERTEX_IR.replace("!6 = !{!7, !15, null}", "!6 = !{!7, null, null}");
    let error = instrument_output(&outputless, mapping(), 0).expect_err("no output rejected");
    assert!(matches!(error, lampas_shader::Error::DxilUnsupported(_)));
}

const TYPED_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  %1 = call i32 @dx.op.loadInput.i32(i32 4, i32 2, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %2 = call i32 @dx.op.loadInput.i32(i32 4, i32 1, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %3 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %4 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 1, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  %5 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 2, i32 undef)  ; LoadInput(inputSigId,rowIndex,colIndex,gsVertexAxis)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %3)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 1, float %4)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 2, float %5)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 3, float 1.000000e+00)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 1, i32 0, i8 0, i32 %2)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 1, i32 0, i8 1, i32 %1)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 2, i32 0, i8 0, i32 1)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 2, i32 0, i8 1, i32 2)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.i32(i32 5, i32 2, i32 0, i8 2, i32 3)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f16(i32 5, i32 3, i32 0, i8 0, half 0xH3C00)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f16(i32 5, i32 3, i32 0, i8 1, half 0xH4000)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  call void @dx.op.storeOutput.f32(i32 5, i32 4, i32 0, i8 0, float 5.000000e-01)  ; StoreOutput(outputSigId,rowIndex,colIndex,value)
  ret void
}

; Function Attrs: nounwind readnone
declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind readnone
declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32) #0

; Function Attrs: nounwind
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #1

; Function Attrs: nounwind
declare void @dx.op.storeOutput.i32(i32, i32, i32, i8, i32) #1

; Function Attrs: nounwind
declare void @dx.op.storeOutput.f16(i32, i32, i32, i8, half) #1

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.viewIdState = !{!4}
!dx.entryPoints = !{!5}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 2}
!2 = !{i32 1, i32 9}
!3 = !{!"vs", i32 6, i32 2}
!4 = !{[11 x i32] [i32 9, i32 15, i32 1, i32 2, i32 4, i32 0, i32 16, i32 0, i32 0, i32 0, i32 32]}
!5 = !{void ()* @main, !"main", !6, null, !25}
!6 = !{!7, !14, null}
!7 = !{!8, !11, !13}
!8 = !{i32 0, !"POSITION", i8 9, i8 0, !9, i8 0, i32 1, i8 3, i32 0, i8 0, !10}
!9 = !{i32 0}
!10 = !{i32 3, i32 7}
!11 = !{i32 1, !"SV_InstanceID", i8 5, i8 2, !9, i8 0, i32 1, i8 1, i32 1, i8 0, !12}
!12 = !{i32 3, i32 1}
!13 = !{i32 2, !"SV_VertexID", i8 5, i8 1, !9, i8 0, i32 1, i8 1, i32 2, i8 0, !12}
!14 = !{!15, !17, !19, !21, !23}
!15 = !{i32 0, !"SV_Position", i8 9, i8 3, !9, i8 4, i32 1, i8 4, i32 0, i8 0, !16}
!16 = !{i32 3, i32 15}
!17 = !{i32 1, !"TEXCOORD", i8 4, i8 0, !9, i8 1, i32 1, i8 2, i32 1, i8 0, !18}
!18 = !{i32 3, i32 3}
!19 = !{i32 2, !"TEXCOORD", i8 5, i8 0, !20, i8 1, i32 1, i8 3, i32 2, i8 0, !10}
!20 = !{i32 1}
!21 = !{i32 3, !"TEXCOORD", i8 8, i8 0, !22, i8 2, i32 1, i8 2, i32 3, i8 0, !18}
!22 = !{i32 2}
!23 = !{i32 4, !"TEXCOORD", i8 9, i8 0, !24, i8 2, i32 1, i8 1, i32 3, i8 2, !12}
!24 = !{i32 3}
!25 = !{i32 0, i64 32}"##;

#[test]
fn instrumentation_handles_int_half_and_scalar_outputs() {
    let result = instrument_output(TYPED_IR, mapping(), 0).expect("instrumented");
    assert!(result.ir.contains("zext i16"));
    assert!(result.ir.contains("bitcast half"));
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(
        stores, 12,
        "4 position + 2 int + 3 uint + 2 half + 1 scalar"
    );
    let half = result
        .output
        .slot
        .iter()
        .find(|slot| slot.semantic_index == 2)
        .unwrap();
    assert_eq!(half.scalar.width, 16);
    assert_eq!(half.scalar.kind, ScalarKind::Float);
    let uint = result
        .output
        .slot
        .iter()
        .find(|slot| slot.semantic_index == 1)
        .unwrap();
    assert_eq!(uint.scalar.kind, ScalarKind::UnsignedInt);
    assert_eq!(uint.column_count, 3);
    let sint = result
        .output
        .slot
        .iter()
        .find(|slot| slot.semantic_index == 0 && slot.name == "TEXCOORD" && slot.row == 1)
        .unwrap();
    assert_eq!(sint.scalar.kind, ScalarKind::SignedInt);
    let scalar = result
        .output
        .slot
        .iter()
        .find(|slot| slot.semantic_index == 3)
        .unwrap();
    assert_eq!(scalar.column_count, 1);
    assert_eq!(scalar.start_column, 2);
}

#[test]
fn typed_ir_metadata_keeps_all_output_rows() {
    let result = instrument_output(TYPED_IR, mapping(), 0).expect("instrumented");
    assert_eq!(result.output.slot.len(), 5);
}
