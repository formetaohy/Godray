;
; Note: shader requires additional functionality:
;       Wave level operations
;
;
; Input signature:
;
; Name                 Index   Mask Register SysValue  Format   Used
; -------------------- ----- ------ -------- -------- ------- ------
; no parameters
;
; Output signature:
;
; Name                 Index   Mask Register SysValue  Format   Used
; -------------------- ----- ------ -------- -------- ------- ------
; no parameters
; shader hash: 11e7630f455b62c1c3e9e17e96cdcbd1
;
; Pipeline Runtime Information: 
;
;PSVRuntimeInfo:
; Compute Shader
; NumThreads=(4,1,1)
; MinimumExpectedWaveLaneCount: 0
; MaximumExpectedWaveLaneCount: 4294967295
; UsesViewID: false
; SigInputElements: 0
; SigOutputElements: 0
; SigPatchConstOrPrimElements: 0
; SigInputVectors: 0
; SigOutputVectors[0]: 0
; SigOutputVectors[1]: 0
; SigOutputVectors[2]: 0
; SigOutputVectors[3]: 0
; EntryFunctionName: cs_main
;
;
; Buffer Definitions:
;
;
; Resource Bindings:
;
; Name                                 Type  Format         Dim      ID      HLSL Bind  Count
; ------------------------------ ---------- ------- ----------- ------- -------------- ------
;
target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @cs_main() {
  %1 = call i32 @dx.op.threadId.i32(i32 93, i32 0)  ; ThreadId(component)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 1)  ; ThreadId(component)
  %3 = call i32 @dx.op.threadId.i32(i32 93, i32 2)  ; ThreadId(component)
  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007)  ; WaveReadLaneFirst(value)
  %5 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1818851428)  ; WaveReadLaneFirst(value)
  %6 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1836016416)  ; WaveReadLaneFirst(value)
  %7 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1702131056)  ; WaveReadLaneFirst(value)
  %8 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 744760608)  ; WaveReadLaneFirst(value)
  %9 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 623666213)  ; WaveReadLaneFirst(value)
  %10 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538968164)  ; WaveReadLaneFirst(value)
  %11 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %12 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %13 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %14 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %15 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %16 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %17 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %18 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %19 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %20 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %1)  ; WaveReadLaneFirst(value)
  %21 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %2)  ; WaveReadLaneFirst(value)
  %22 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 %3)  ; WaveReadLaneFirst(value)
  %23 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007)  ; WaveReadLaneFirst(value)
  %24 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1818851428)  ; WaveReadLaneFirst(value)
  %25 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1953066016)  ; WaveReadLaneFirst(value)
  %26 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1818325605)  ; WaveReadLaneFirst(value)
  %27 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 2434336)  ; WaveReadLaneFirst(value)
  %28 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %29 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %30 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %31 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %32 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %33 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %34 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %35 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %36 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %37 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  %38 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 538976288)  ; WaveReadLaneFirst(value)
  ret void
}

; Function Attrs: nounwind readnone
declare i32 @dx.op.threadId.i32(i32, i32) #0

; Function Attrs: nounwind
declare i32 @dx.op.waveReadLaneFirst.i32(i32, i32) #1

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.valver = !{!2}
!dx.shaderModel = !{!3}
!dx.entryPoints = !{!4}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{i32 1, i32 9}
!3 = !{!"cs", i32 6, i32 0}
!4 = !{void ()* @cs_main, !"cs_main", null, null, !5}
!5 = !{i32 0, i64 524288, i32 4, !6}
!6 = !{i32 4, i32 1, i32 1}
