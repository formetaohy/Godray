use lampas_direct3d::windows::{InstrumentationEvent, InstrumentationReport, ValidationReport};
use lampas_query::adapter::direct3d::instrumentation_text;

#[test]
fn instrumentation_text_lists_metrics_and_event_values() {
    let report = InstrumentationReport {
        frame: 12,
        events: vec![InstrumentationEvent {
            event: 34,
            kind: "draw-indexed",
            metrics: [6, 2, 4, 0, 0, 2, 2, 128, 0, 0, 0],
        }],
        validation: Some(ValidationReport::default()),
    };
    let text = instrumentation_text(12, &report);
    assert!(text.contains("instrumentation frame 12 metrics=11 events=1"));
    assert!(
        text.contains("metric index=0 name=iaVertices description=\"Input assembler vertices\"")
    );
    assert!(text.contains(
        "value event=34 kind=draw-indexed iaVertices=6 iaPrimitives=2 vsInvocations=4 gsInvocations=0 gsPrimitives=0 cInvocations=2 cPrimitives=2 psInvocations=128 hsInvocations=0 dsInvocations=0 csInvocations=0"
    ));
    assert!(text.contains("validation errors 0"));
}
