use lampas_shader::dxil::msout::{MeshAddressing, instrument_mesh, instrument_task};

const MESH_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

@"\01?scratch@@3IA" = external addrspace(3) global i32, align 4

define void @main() {
  %1 = call i32 @dx.op.threadIdInGroup.i32(i32 95, i32 0)  ; ThreadIdInGroup(component)
  call void @dx.op.setMeshOutputCounts(i32 168, i32 4, i32 2)  ; SetMeshOutputCounts(numVertices,numPrimitives)
  %2 = icmp eq i32 %1, 0
  br i1 %2, label %3, label %5

; <label>:3                                       ; preds = %0
  %4 = call i32 @dx.op.groupId.i32(i32 94, i32 0)  ; GroupId(component)
  store i32 %4, i32 addrspace(3)* @"\01?scratch@@3IA", align 4, !tbaa !19
  br label %5

; <label>:5                                       ; preds = %3, %0
  call void @dx.op.barrier(i32 80, i32 9)  ; Barrier(barrierMode)
  %6 = load i32, i32 addrspace(3)* @"\01?scratch@@3IA", align 4, !tbaa !19
  %7 = icmp ult i32 %1, 4
  br i1 %7, label %8, label %10

; <label>:8                                       ; preds = %5
  %9 = uitofp i32 %1 to float
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 0, i32 0, i8 0, float %9, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 0, i32 0, i8 1, float 0.000000e+00, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 0, i32 0, i8 2, float 0.000000e+00, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 0, i32 0, i8 3, float 1.000000e+00, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 1, i32 0, i8 0, float 0.000000e+00, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  call void @dx.op.storeVertexOutput.f32(i32 171, i32 1, i32 0, i8 1, float 0.000000e+00, i32 %1)  ; StoreVertexOutput(outputSigId,rowIndex,colIndex,value,vertexIndex)
  br label %10

; <label>:10                                      ; preds = %8, %5
  %11 = icmp ult i32 %1, 2
  br i1 %11, label %12, label %14

; <label>:12                                      ; preds = %10
  call void @dx.op.emitIndices(i32 169, i32 %1, i32 0, i32 1, i32 2)  ; EmitIndices(PrimitiveIndex,VertexIndex0,VertexIndex1,VertexIndex2)
  %13 = add i32 %6, %1
  call void @dx.op.storePrimitiveOutput.i32(i32 172, i32 0, i32 0, i8 0, i32 %13, i32 %1)  ; StorePrimitiveOutput(outputSigId,rowIndex,colIndex,value,primitiveIndex)
  br label %14

; <label>:14                                      ; preds = %12, %10
  ret void
}

; Function Attrs: nounwind
declare void @dx.op.emitIndices(i32, i32, i32, i32, i32) #0

; Function Attrs: nounwind readnone
declare i32 @dx.op.threadIdInGroup.i32(i32, i32) #1

; Function Attrs: nounwind readnone
declare i32 @dx.op.groupId.i32(i32, i32) #1

; Function Attrs: nounwind
declare void @dx.op.storeVertexOutput.f32(i32, i32, i32, i8, float, i32) #0

; Function Attrs: nounwind
declare void @dx.op.storePrimitiveOutput.i32(i32, i32, i32, i8, i32, i32) #0

; Function Attrs: nounwind
declare void @dx.op.setMeshOutputCounts(i32, i32, i32) #0

; Function Attrs: noduplicate nounwind
declare void @dx.op.barrier(i32, i32) #2

attributes #0 = { nounwind }
attributes #1 = { nounwind readnone }
attributes #2 = { noduplicate nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.viewIdState = !{!4}
!dx.entryPoints = !{!5}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 5}
!2 = !{i32 1, i32 9}
!3 = !{!"ms", i32 6, i32 5}
!4 = !{[3 x i32] [i32 0, i32 6, i32 1]}
!5 = !{void ()* @main, !"main", !6, null, !16}
!6 = !{null, !7, !13}
!7 = !{!8, !11}
!8 = !{i32 0, !"SV_Position", i8 9, i8 3, !9, i8 4, i32 1, i8 4, i32 0, i8 0, !10}
!9 = !{i32 0}
!10 = !{i32 3, i32 15}
!11 = !{i32 1, !"TEXCOORD", i8 9, i8 0, !9, i8 2, i32 1, i8 2, i32 1, i8 0, !12}
!12 = !{i32 3, i32 3}
!13 = !{!14}
!14 = !{i32 0, !"SV_PrimitiveID", i8 5, i8 10, !9, i8 1, i32 1, i8 1, i32 0, i8 0, !15}
!15 = !{i32 3, i32 1}
!16 = !{i32 9, !17}
!17 = !{!18, i32 4, i32 2, i32 2, i32 0}
!18 = !{i32 4, i32 1, i32 1}
!19 = !{!20, !20, i64 0}
!20 = !{!"int", !21, i64 0}
!21 = !{!"omnipotent char", !22, i64 0}
!22 = !{!"Simple C/C++ TBAA"}
"##;

const TASK_IR: &str = r##"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%struct.Payload = type { i32 }

@"\01?payload@@3UPayload@@A" = external addrspace(3) global %struct.Payload, align 4

define void @main() {
  %1 = call i32 @dx.op.threadIdInGroup.i32(i32 95, i32 0)  ; ThreadIdInGroup(component)
  %2 = icmp eq i32 %1, 0
  br i1 %2, label %3, label %4

; <label>:3                                       ; preds = %0
  store i32 3, i32 addrspace(3)* getelementptr inbounds (%struct.Payload, %struct.Payload addrspace(3)* @"\01?payload@@3UPayload@@A", i32 0, i32 0), align 4, !tbaa !8
  br label %4

; <label>:4                                       ; preds = %3, %0
  call void @dx.op.barrier(i32 80, i32 9)  ; Barrier(barrierMode)
  call void @dx.op.dispatchMesh.struct.Payload(i32 173, i32 2, i32 1, i32 1, %struct.Payload addrspace(3)* nonnull @"\01?payload@@3UPayload@@A")  ; DispatchMesh(threadGroupCountX,threadGroupCountY,threadGroupCountZ,payload)
  ret void
}

; Function Attrs: nounwind readnone
declare i32 @dx.op.threadIdInGroup.i32(i32, i32) #0

; Function Attrs: noduplicate nounwind
declare void @dx.op.barrier(i32, i32) #1

; Function Attrs: nounwind
declare void @dx.op.dispatchMesh.struct.Payload(i32, i32, i32, i32, %struct.Payload addrspace(3)*) #2

attributes #0 = { nounwind readnone }
attributes #1 = { noduplicate nounwind }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.entryPoints = !{!4}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 5}
!2 = !{i32 1, i32 9}
!3 = !{!"as", i32 6, i32 5}
!4 = !{void ()* @main, !"main", null, null, !5}
!5 = !{i32 10, !6}
!6 = !{!7, i32 4}
!7 = !{i32 4, i32 1, i32 1}
!8 = !{!9, !9, i64 0}
!9 = !{!"int", !10, i64 0}
!10 = !{!"omnipotent char", !11, i64 0}
!11 = !{!"Simple C/C++ TBAA"}
"##;

fn linear() -> MeshAddressing {
    MeshAddressing::Linear { dims: [3, 2, 1] }
}

#[test]
fn mesh_instrumentation_layout_matches_signature_packing() {
    let result = instrument_mesh(MESH_IR, linear(), 0).expect("instrumented");
    let layout = &result.layout;
    assert_eq!(layout.vertex_slot.len(), 2);
    assert_eq!(layout.primitive_slot.len(), 1);
    assert_eq!(layout.max_vertices, 4);
    assert_eq!(layout.max_primitives, 2);
    assert_eq!(layout.indices_per_primitive, 3);
    let position = &layout.vertex_slot[0];
    assert_eq!(position.name, "SV_Position");
    assert_eq!(position.offset, 0);
    let texcoord = &layout.vertex_slot[1];
    assert_eq!(texcoord.offset, 16);
    assert_eq!(layout.vertex_stride, 32);
    let primitive = &layout.primitive_slot[0];
    assert_eq!(primitive.name, "SV_PrimitiveID");
    assert_eq!(primitive.offset, 0);
    assert_eq!(layout.primitive_stride, 16);
    assert_eq!(layout.indices_offset, 32);
    assert_eq!(layout.indices_bytes, 32);
    assert_eq!(layout.vertex_data_offset, 64);
    assert_eq!(layout.primitive_data_offset, 192);
    assert_eq!(layout.meshlet_stride, 224);
}

#[test]
fn mesh_instrumentation_mirrors_stores_indices_and_counts() {
    let result = instrument_mesh(MESH_IR, linear(), 0).expect("instrumented");
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(
        stores, 12,
        "six vertex components + one primitive component + three index corners + two counts"
    );
    assert!(result.ir.contains("mul i32 %ms.mid, 224"));
    assert!(
        result
            .ir
            .contains("%ms.gx = call i32 @dx.op.groupId.i32(i32 94, i32 0)")
    );
    assert!(result.ir.contains("mul i32 %ms.gy, 3"));
    assert!(result.ir.contains("mul i32 %ms.gz, 6"));
    assert!(result.ir.contains("mul i32 %1, 12"));
    assert!(result.ir.contains("mul i32 %1, 32"));
}

#[test]
fn mesh_ticket_addressing_allocates_slots_with_atomics() {
    let result = instrument_mesh(MESH_IR, MeshAddressing::Ticket, 0).expect("instrumented");
    assert!(result.ir.contains("dx.op.atomicBinOp.i32"));
    assert!(result.ir.contains("zext i1 %ms.lane0 to i32"));
    assert!(
        result
            .ir
            .contains("@lampas.mesh.ticket = external addrspace(3) global [4 x i32]")
    );
    assert!(
        result
            .ir
            .contains("getelementptr [4 x i32], [4 x i32] addrspace(3)* @lampas.mesh.ticket")
    );
    let barriers = result.ir.matches("call void @dx.op.barrier").count();
    assert_eq!(
        barriers, 2,
        "the injected broadcast barrier joins the shader's own"
    );
    assert!(!result.ir.contains("br i1 %ms.lane0"));
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(stores, 12);
}

#[test]
fn mesh_instrumentation_rejects_non_mesh_profiles() {
    let vertex = MESH_IR.replace("!\"ms\"", "!\"vs\"");
    let error = instrument_mesh(&vertex, linear(), 0).expect_err("vertex rejected");
    assert!(matches!(error, lampas_shader::Error::DxilUnsupported(_)));
}

#[test]
fn task_instrumentation_mirrors_dispatch_counts() {
    let result = instrument_task(TASK_IR, MeshAddressing::Linear { dims: [2, 1, 1] }, 0)
        .expect("instrumented");
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(stores, 3, "one store per dispatch dimension");
    assert!(
        result
            .ir
            .contains("%ts.gx = call i32 @dx.op.groupId.i32(i32 94, i32 0)")
    );
    assert!(result.ir.contains("mul i32 %ts.gy, 2"));
    assert!(result.ir.contains("mul i32 %ts.gz, 2"));
    assert!(result.ir.contains("mul i32 %ts.sid, 16"));
    assert!(!result.ir.contains("br i1 %ts.zero"));
    assert_eq!(result.slot_stride, 16);
}

#[test]
fn task_instrumentation_rejects_mesh_shaders() {
    let error = instrument_task(MESH_IR, MeshAddressing::Linear { dims: [1, 1, 1] }, 0)
        .expect_err("mesh rejected");
    assert!(matches!(error, lampas_shader::Error::DxilUnsupported(_)));
}

#[test]
fn task_ticket_addressing_allocates_slots_with_atomics() {
    let result = instrument_task(TASK_IR, MeshAddressing::Ticket, 0).expect("instrumented");
    assert!(result.ir.contains("dx.op.atomicBinOp.i32"));
    assert!(result.ir.contains("zext i1 %ts.lane0 to i32"));
    assert!(
        result
            .ir
            .contains("@lampas.task.ticket = external addrspace(3) global [4 x i32]")
    );
    assert!(
        result
            .ir
            .contains("getelementptr [4 x i32], [4 x i32] addrspace(3)* @lampas.task.ticket")
    );
    assert!(result.ir.contains("mul i32 %ts.sid, 16"));
    assert!(result.ir.contains("add i32 %ts.base, 16"));
    assert!(!result.ir.contains("%ts.gx = call i32 @dx.op.groupId"));
    let stores = result
        .ir
        .matches("call void @dx.op.bufferStore.i32")
        .count();
    assert_eq!(stores, 3, "one store per dispatch dimension");
}
