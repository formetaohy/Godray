pub mod annotation;
pub mod capability;
pub mod codec;
pub mod diagnostic;
pub mod direct3d;
pub mod direct3d11;
pub mod error;
pub mod metal;
pub mod overdraw;
pub mod profile;
pub mod record;
pub mod stage;
pub mod state_override;
pub mod vulkan;

pub use crate::stage::{
    ContentCaptureStats, ContentContents, ContentFragment, ContentFragmentError,
    ContentFragmentSource, ContentPartReuse, ContentPartReuseMap, ContentRange, ContentReuse,
    ContentReuseMap, ContentSource, ContentSpan, ContentStage, ResourceAccess,
    content_capture_stats, content_end_resources, content_ranges_cover, diff_content_spans,
    resolve_content, resolve_content_fragments, validate_content_reuse,
};
pub use annotation::{Annotation, AnnotationRecord, AnnotationTarget, Annotations};
pub use diagnostic::{DiagnosticMessage, DiagnosticSeverity, d3d_category_name};
pub use error::{Error, Result};
pub use overdraw::{
    OVERDRAW_BATCH_ALIGNMENT, OVERDRAW_BATCH_BUDGET, OVERDRAW_BATCH_MAX_EVENTS, OverdrawBatch,
    OverdrawBatchPlacement, OverdrawCoverage, OverdrawRequest, OverdrawSamples, OverdrawSparse,
    plan_overdraw_batches,
};
pub use record::{
    COMMAND_BLOCK_TARGET_BYTES, CommandBlockDecoder, CommandBlockEncoder, CommandBlockScanner,
    CommandRun, Record,
};
pub use state_override::{
    BlendFactor, BlendOp, COLOR_MASK_ALL, COLOR_MASK_ALPHA, COLOR_MASK_BLUE, COLOR_MASK_GREEN,
    COLOR_MASK_RED, CompareOp, DepthBiasOverride, FaceCull, FillMode, FrontFace, LogicOp,
    PrimitiveTopology, ScissorOverride, SlotOverride, StateOverride, StencilFaceOverride,
    StencilOp, ViewportOverride, metal_color_write_mask,
};
pub use vulkan::names;
