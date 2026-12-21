use lampas_core::GraphicsApi;
use lampas_model::capability::{CapabilityAction, CapabilityDiagnostic};
use lampas_model::metal as md;

pub fn capability_risks(capture: &lampas_metal::file::Capture) -> Vec<CapabilityDiagnostic> {
    let mut risks = Vec::new();
    let uses_raytracing = capture.resources.values().any(|resource| {
        matches!(
            &resource.resource.kind,
            md::ResourceKind::AccelerationStructure(_)
        )
    }) || capture.frames.values().any(|frame| {
        frame.commands.iter().any(|command| {
            matches!(
                command,
                md::Command::BeginAccelerationStructure
                    | md::Command::BuildAccelerationStructure { .. }
                    | md::Command::RefitAccelerationStructure { .. }
                    | md::Command::CopyAccelerationStructure { .. }
                    | md::Command::CopyAndCompactAccelerationStructure { .. }
                    | md::Command::WriteCompactedAccelerationStructureSize { .. }
                    | md::Command::SetRenderAccelerationStructure { .. }
                    | md::Command::SetComputeAccelerationStructure { .. }
            )
        })
    });
    if uses_raytracing {
        risks.push(CapabilityDiagnostic::risk(
            GraphicsApi::Metal,
            "raytracing",
            "MTLDevice.supportsRaytracing",
            CapabilityAction::ClearFeature,
            "replay requires a Metal device that supports raytracing for the captured frame",
        ));
    }
    let uses_argument_tables = capture.frames.values().any(|frame| {
        frame.commands.iter().any(|command| {
            matches!(
                command,
                md::Command::SetRenderArgumentTable { .. }
                    | md::Command::SetComputeArgumentTable(_)
                    | md::Command::SetArgumentTableState { .. }
            )
        })
    });
    if uses_argument_tables {
        risks.push(CapabilityDiagnostic::risk(
            GraphicsApi::Metal,
            "metal4-argument-tables",
            "Metal 4 argument tables",
            CapabilityAction::ClearFeature,
            "replay requires a Metal device and runtime that expose Metal 4 argument tables for the captured frame",
        ));
    }
    let uses_machine_learning = capture.frames.values().any(|frame| {
        frame.commands.iter().any(|command| {
            matches!(
                command,
                md::Command::BeginMachineLearning
                    | md::Command::SetMachineLearningPipelineState(_)
                    | md::Command::SetMachineLearningArgumentTable(_)
                    | md::Command::CopyTensor { .. }
            )
        })
    }) || !capture.machine_learning_pipelines.is_empty();
    if uses_machine_learning {
        risks.push(CapabilityDiagnostic::risk(
            GraphicsApi::Metal,
            "machine-learning",
            "Metal 4 machine learning encoders and tensors",
            CapabilityAction::ClearFeature,
            "replay requires a Metal device and runtime that expose Metal 4 machine learning encoders and tensors for the captured frame",
        ));
    }
    risks.sort();
    risks.dedup();
    risks
}
