use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::frame::Capture;
use ash::vk;
use ash::vk::Handle;
use godray_core::ObjectId;
use godray_image::PixelFormat;
use godray_model::capability::{CapabilityAction, CapabilityDiagnostic};
use godray_model::vulkan::indirect::{
    GeneratedCommandsInfoExt, GeneratedCommandsPipelineInfo, GeneratedCommandsShaderInfo,
    STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_EXT,
    STRUCTURE_TYPE_GENERATED_COMMANDS_PIPELINE_INFO_EXT,
    STRUCTURE_TYPE_GENERATED_COMMANDS_SHADER_INFO_EXT,
};
use godray_model::vulkan::layout::aspect_flag;
use godray_model::vulkan::{
    AccelerationStructureBuild, Attachment, BufferBarrier, BuildGeometry, BuildRange, BuildRanges,
    Command, Completeness, Content, ContentLayer, ContentSamples, ContentSnapshot,
    DescriptorBindingContent, DescriptorContent, DynamicState, ImageBarrier, MemoryBarrier, Object,
    SbtRegion, SemaphoreSignal, Submission, SubmissionKind, SubresourceRange,
};

use crate::context::{
    BarrierAccessFlags3, BindHeapInfo, Context, DeviceAddressRange, HostAddressRangeConst,
    PushDataInfo, STRUCTURE_TYPE_MEMORY_BARRIER_ACCESS_FLAGS_3, image_layout, raw_clear,
};
use crate::descriptor;
use crate::error::{Error, check};
use crate::object::{Scene, preserved_store};

const GRAPHICS_BIND_POINT: u32 = 0;
const COMPUTE_BIND_POINT: u32 = 1;
const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;

#[derive(Clone, Debug)]
pub struct Options {
    pub compare: bool,
    pub validate: bool,
    pub profile: bool,
    pub profile_counters: bool,
    pub boundary: Option<Boundary>,
    pub target: Option<ObjectId>,
    pub frame: Option<u32>,
    pub variant: Option<Variant>,
    pub overrides: crate::overrides::Overrides,
    pub state: godray_model::StateOverride,
    pub image_compare: Option<godray_image::ImageCompareOptions>,
}

#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub event: u32,
    pub kind: crate::frame::history::VariantKind,
}

#[derive(Clone, Copy, Debug)]
pub struct Boundary {
    pub event: u32,
    pub depth: u32,
    pub resource: Option<ObjectId>,
    pub probe: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            compare: true,
            validate: false,
            profile: false,
            profile_counters: false,
            boundary: None,
            target: None,
            frame: None,
            variant: None,
            overrides: crate::overrides::Overrides::default(),
            state: godray_model::StateOverride::default(),
            image_compare: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub identical: bool,
    pub proven: bool,
    pub total_bytes: u64,
    pub differing_bytes: u64,
    pub tolerated_bytes: u64,
    pub images: Vec<godray_image::ImageDifferenceRecord>,
    pub unreadable_bytes: u64,
    pub unverified_bytes: u64,
    pub unproven_bytes: u64,
    pub discarded_bytes: u64,
    pub relocated_bytes: u64,
    pub nondeterministic_bytes: u64,
    pub unordered_bytes: u64,
    pub uncovered_resources: usize,
    pub uncovered_bytes: u64,
    pub uncaptured_resources: usize,
    pub uncaptured_bytes: u64,
    pub end_only_resources: usize,
    pub end_only_bytes: u64,
    pub compared_resources: usize,
    pub max_difference: u8,
    pub first_difference: Option<(ObjectId, u64)>,
    pub unordered: Vec<crate::frame::UnorderedSpan>,
    pub differences: Vec<crate::verify::Difference>,
}

impl Comparison {
    pub fn unresolved_differing(&self) -> u64 {
        self.differing_bytes.saturating_sub(self.tolerated_bytes)
    }

    pub fn equivalent(&self) -> bool {
        self.proven && self.unresolved_differing() == 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
}

impl ValidationReport {
    pub fn errors(&self) -> usize {
        self.messages
            .iter()
            .filter(|message| message.starts_with("error"))
            .count()
    }

    pub fn merge(&mut self, other: ValidationReport) {
        for message in other.messages {
            if !self.messages.contains(&message) {
                self.messages.push(message);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProbeResult<T> {
    pub value: T,
    pub validation: Option<ValidationReport>,
}

pub fn merge_validation(slot: &mut Option<ValidationReport>, incoming: Option<ValidationReport>) {
    if let Some(incoming) = incoming {
        match slot {
            Some(existing) => existing.merge(incoming),
            None => *slot = Some(incoming),
        }
    }
}

fn validation_report(federation: &crate::federation::Federation) -> Option<ValidationReport> {
    federation
        .validation
        .as_ref()
        .map(|validation| ValidationReport {
            messages: validation.messages(),
        })
}

pub use godray_model::profile::{GpuProfile as Profile, ProfileSpan};

#[derive(Clone, Copy, Debug)]
pub struct BufferRange {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct BufferRead {
    pub buffer: ObjectId,
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct SecondaryStats {
    executions: BTreeMap<u32, usize>,
    reused: usize,
}

impl SecondaryStats {
    pub fn record(&mut self, recording: u32) {
        *self.executions.entry(recording).or_default() += 1;
    }

    pub fn record_reuse(&mut self) {
        self.reused = self.reused.saturating_add(1);
    }

    pub fn total(&self) -> usize {
        self.executions.values().copied().sum()
    }

    pub fn recordings(&self) -> usize {
        self.executions.len()
    }

    pub fn repeated(&self) -> usize {
        self.total().saturating_sub(self.recordings())
    }

    pub fn reused(&self) -> usize {
        self.reused
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SecondaryKey {
    recording: u32,
    realm: usize,
    family: u32,
    descriptor_sequence: u64,
}

#[derive(Clone, Debug)]
pub struct ImageReadback {
    pub image: ObjectId,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub aspect: godray_image::ImageAspect,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub device: String,
    pub image: Option<ImageReadback>,
    pub comparison: Option<Comparison>,
    pub queries: QueryComparison,
    pub warnings: Vec<String>,
    pub capabilities: Vec<CapabilityDiagnostic>,
    pub submissions: usize,
    pub command_buffers: usize,
    pub secondary: SecondaryStats,
    pub multisample: crate::multisample::MultisampleStats,
    pub content: crate::content::ContentStats,
    pub boundary: Option<u32>,
    pub validation: Option<ValidationReport>,
    pub profile: Option<Profile>,
    pub overrides: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct QueryComparison {
    pub verified: usize,
    pub mismatched: usize,
    pub unavailable: usize,
    pub superseded: usize,
    pub not_reproducible: usize,
    pub skipped_commands: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueryProvenance {
    Compared,
    NotReproducible,
}

pub fn replay(capture: &Capture, options: &Options) -> Result<Report, Error> {
    let (replayer, model) = execute(capture, options)?;
    finish_replay(capture, options, replayer, &model)
}

pub fn replay_with_federation(
    capture: &Capture,
    options: &Options,
    federation: crate::federation::Federation,
) -> Result<Report, Error> {
    replay_with_shared_federation(capture, options, Arc::new(federation))
}

pub fn replay_with_shared_federation(
    capture: &Capture,
    options: &Options,
    federation: Arc<crate::federation::Federation>,
) -> Result<Report, Error> {
    let model = prepare_model(capture, options)?;
    replay_with_shared_federation_and_model(capture, options, federation, &model)
}

pub fn replay_with_shared_federation_and_model(
    capture: &Capture,
    options: &Options,
    federation: Arc<crate::federation::Federation>,
    model: &crate::frame::Frame,
) -> Result<Report, Error> {
    let (replayer, _) = execute_core_with(capture, options, None, Some(federation), model)?;
    finish_replay(capture, options, replayer, model)
}

fn finish_replay(
    capture: &Capture,
    options: &Options,
    mut replayer: Replayer,
    model: &crate::frame::Frame,
) -> Result<Report, Error> {
    let frame = model.frame;
    let mut unordered = model.unordered.clone();
    let unordered_before = unordered.len();
    unordered.retain(|span| {
        !matches!(
            capture
                .objects
                .get(span.resource)
                .map(|entry| &entry.object),
            Some(godray_model::vulkan::Object::AccelerationStructure(_))
        )
    });
    if unordered.len() != unordered_before {
        replayer.warnings.push(format!(
            "{} unordered acceleration structure span(s) were left out of the comparison because their contents are implementation-defined and were never compared",
            unordered_before - unordered.len()
        ));
    }
    trace("queries");
    let mut queries = replayer.verify_queries(capture, frame)?;
    queries.skipped_commands = replayer.skipped_query_commands;
    trace("readback");
    let target = options
        .target
        .or_else(|| options.boundary.and_then(|boundary| boundary.resource));
    let readback = match target {
        Some(target) => Some(replayer.readback(capture, frame, target)?),
        None => replayer.readback_presented(capture, frame)?,
    };
    let overrides_active = !options.overrides.is_empty() || !options.state.is_empty();
    if overrides_active && options.compare {
        replayer.warnings.push(
            "content comparison skipped because replay overrides replace captured data".to_owned(),
        );
    }
    let mut comparison = match options.compare && !overrides_active && replayer.remaining.is_none()
    {
        true => Some(replayer.verify_resources(
            capture,
            frame,
            model,
            &unordered,
            options.image_compare,
        )?),
        false => None,
    };
    if let Some(comparison) = comparison.as_mut()
        && !comparison.unordered.is_empty()
    {
        comparison.identical = false;
        comparison.proven = false;
        replayer.warnings.push(format!(
            "the capture leaves {} span(s) of resource(s) accessed without any semaphore chain, barrier or host synchronization ordering the accesses, so replay reproduced the interleaving the capture happened to observe and cannot prove those spans: {}",
            comparison.unordered.len(),
            comparison
                .unordered
                .iter()
                .take(8)
                .map(|span| span.describe())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if !unordered.is_empty() && comparison.is_none() {
        replayer.warnings.push(format!(
            "the capture leaves {} span(s) of resource(s) accessed without any semaphore chain, barrier or host synchronization ordering the accesses, so replay reproduced the interleaving the capture happened to observe: {}",
            unordered.len(),
            unordered
                .iter()
                .take(8)
                .map(|span| span.describe())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    let profile = replayer
        .profile_data
        .take()
        .map(|data| profile_report(model, data));
    trace("report");
    let validation = validation_report(&replayer.federation);
    let mut overrides = options.overrides.summary();
    overrides.extend(
        options
            .state
            .summary()
            .into_iter()
            .map(|line| format!("state {line}")),
    );
    let report = Report {
        device: replayer.federation.name(),
        image: readback.map(Readback::into_image),
        comparison,
        queries,
        warnings: std::mem::take(&mut replayer.warnings),
        capabilities: std::mem::take(&mut replayer.capabilities),
        submissions: capture
            .frame_ops_for(frame)
            .filter(|operation| matches!(operation, crate::frame::FrameOp::Submit(_)))
            .count(),
        command_buffers: replayer.command_buffer_count,
        secondary: replayer.secondary,
        multisample: replayer.multisample,
        content: replayer.content,
        boundary: options.boundary.map(|boundary| boundary.event),
        validation,
        profile,
        overrides,
    };
    Ok(report)
}

pub fn read_buffers(
    capture: &Capture,
    options: &Options,
    ranges: &[BufferRange],
) -> Result<ProbeResult<Vec<BufferRead>>, Error> {
    let (mut replayer, model) = execute(capture, options)?;
    let validation = validation_report(&replayer.federation);
    let mut value = replayer.read_buffers(capture, model.frame, ranges)?;
    for read in &mut value {
        replayer
            .patcher
            .restore_captured(read.buffer, read.offset, &mut read.data);
    }
    Ok(ProbeResult { value, validation })
}

#[derive(Clone, Copy, Debug)]
pub struct PixelProbe {
    pub image: ObjectId,
    pub x: u32,
    pub y: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub aspect: godray_image::ImageAspect,
}

#[derive(Clone, Debug)]
pub struct PixelValue {
    pub probe: PixelProbe,
    pub format: PixelFormat,
    pub window: godray_image::TexelWindow,
    pub samples: Vec<Vec<u8>>,
}

pub fn read_pixels(
    capture: &Capture,
    options: &Options,
    probes: &[PixelProbe],
) -> Result<ProbeResult<Vec<PixelValue>>, Error> {
    let (mut replayer, model) = execute(capture, options)?;
    let validation = validation_report(&replayer.federation);
    let value = replayer.read_pixels(capture, model.frame, probes)?;
    Ok(ProbeResult { value, validation })
}

pub fn read_content(
    capture: &Capture,
    options: &Options,
    resource: ObjectId,
) -> Result<ProbeResult<ContentSnapshot>, Error> {
    let (mut replayer, model) = execute(capture, options)?;
    let validation = validation_report(&replayer.federation);
    let value = replayer.read_content(capture, model.frame, resource)?;
    Ok(ProbeResult { value, validation })
}

pub fn profile_frame(
    capture: &Capture,
    options: &Options,
) -> Result<(Profile, Option<ValidationReport>), Error> {
    let (mut replayer, model) = execute(capture, options)?;
    let data = replayer.profile_data.take().ok_or_else(|| {
        Error::ProfileUnsupported("profiling was not requested for this replay".to_owned())
    })?;
    let mut profile = profile_report(&model, data);
    if options.profile_counters {
        for diagnostic in &replayer.capabilities {
            if diagnostic.capability == "performance-query"
                && !profile.diagnostics.contains(&diagnostic.message)
            {
                profile.diagnostics.push(diagnostic.message.clone());
            }
        }
    }
    let validation = validation_report(&replayer.federation);
    Ok((profile, validation))
}

pub fn execute_instrumented(
    capture: &Capture,
    options: &Options,
    instrumentation: &crate::mesh::MeshInstrumentation,
    patch: Option<&crate::mesh::MeshPatch>,
) -> Result<ProbeResult<Vec<u8>>, Error> {
    let (replayer, _, bytes) =
        execute_core(capture, options, Some(Probe::Mesh(instrumentation, patch)))?;
    let validation = validation_report(&replayer.federation);
    let value = bytes.ok_or(Error::UnsupportedCapture(
        "mesh extraction replay produced no output".to_owned(),
    ))?;
    Ok(ProbeResult { value, validation })
}

pub(crate) fn execute_probed(
    capture: &Capture,
    options: &Options,
    probe: &crate::instrument::ShaderProbe,
) -> Result<ProbeResult<Vec<u8>>, Error> {
    Ok(execute_probed_with_addresses(capture, options, probe)?.0)
}

pub(crate) fn execute_probed_batch(
    capture: &Capture,
    options: &Options,
    probe: &crate::instrument::ShaderProbeBatch,
    model: &crate::frame::Frame,
) -> Result<ProbeResult<Vec<u8>>, Error> {
    Ok(execute_probed_batch_with_addresses(capture, options, probe, model)?.0)
}

pub(crate) fn execute_probed_batch_with_addresses(
    capture: &Capture,
    options: &Options,
    probe: &crate::instrument::ShaderProbeBatch,
    model: &crate::frame::Frame,
) -> Result<(ProbeResult<Vec<u8>>, BufferAddressRanges), Error> {
    let (replayer, bytes) = execute_core_with(
        capture,
        options,
        Some(Probe::ShaderBatch(probe)),
        None,
        model,
    )?;
    let validation = validation_report(&replayer.federation);
    let value = bytes.ok_or(Error::UnsupportedCapture(
        "shader probe replay produced no output".to_owned(),
    ))?;
    let addresses = replayer.patcher.replay_buffers();
    Ok((ProbeResult { value, validation }, addresses))
}

pub(crate) type BufferAddressRanges = Vec<(ObjectId, u64, u64)>;

pub(crate) fn execute_probed_with_addresses(
    capture: &Capture,
    options: &Options,
    probe: &crate::instrument::ShaderProbe,
) -> Result<(ProbeResult<Vec<u8>>, BufferAddressRanges), Error> {
    let (replayer, _, bytes) = execute_core(capture, options, Some(Probe::Shader(probe)))?;
    let validation = validation_report(&replayer.federation);
    let value = bytes.ok_or(Error::UnsupportedCapture(
        "shader probe replay produced no output".to_owned(),
    ))?;
    let addresses = replayer.patcher.replay_buffers();
    Ok((ProbeResult { value, validation }, addresses))
}

#[derive(Clone, Copy)]
enum Probe<'a> {
    Mesh(
        &'a crate::instrument::Instrumentation,
        Option<&'a crate::mesh::MeshPatch>,
    ),
    Shader(&'a crate::instrument::ShaderProbe),
    ShaderBatch(&'a crate::instrument::ShaderProbeBatch),
}

impl<'a> Probe<'a> {
    const fn instrumentation(self) -> &'a crate::instrument::Instrumentation {
        match self {
            Self::Mesh(instrumentation, _) => instrumentation,
            Self::Shader(probe) => &probe.instrumentation,
            Self::ShaderBatch(probe) => &probe.instrumentation,
        }
    }
}

fn execute(capture: &Capture, options: &Options) -> Result<(Replayer, crate::frame::Frame), Error> {
    let (replayer, model, _) = execute_core(capture, options, None)?;
    Ok((replayer, model))
}

fn capture_has_ray_tracing(capture: &Capture) -> bool {
    capture.objects.iter().any(|entry| {
        matches!(
            entry.object,
            godray_model::vulkan::Object::RayTracingPipeline(_)
        )
    })
}

fn capture_has_execution_graph(capture: &Capture) -> bool {
    capture.objects.iter().any(|entry| {
        matches!(
            entry.object,
            godray_model::vulkan::Object::ExecutionGraphPipeline(_)
        )
    })
}

fn adopt_execution_graph_nodes(
    scene: &mut Scene,
    capture: &Capture,
    federation: &crate::federation::Federation,
) -> Result<(), Error> {
    use godray_model::vulkan::execution_graph as eg;
    for entry in capture.objects.iter() {
        let Object::ExecutionGraphPipeline(pipeline) = &entry.object else {
            continue;
        };
        let Some(handle) = scene.execution_graph_pipelines.get(&entry.id).copied() else {
            continue;
        };
        let realm = scene.owner(entry.id)?;
        let Some(query) = federation.realms[realm]
            .optional
            .get_execution_graph_pipeline_node_index_amdx
        else {
            if pipeline.nodes.is_empty() {
                continue;
            }
            return Err(Error::MissingExtension("VK_AMDX_shader_enqueue"));
        };
        let mut nodes = HashMap::new();
        for node in &pipeline.nodes {
            let name = std::ffi::CString::new(node.name.as_bytes()).map_err(|_| {
                Error::UnsupportedCapture(
                    "a captured execution graph node name contains an interior null byte"
                        .to_owned(),
                )
            })?;
            let info = eg::PipelineShaderStageNodeCreateInfoAmdx {
                s_type: eg::STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX,
                p_next: std::ptr::null(),
                p_name: name.as_ptr(),
                index: node.index,
            };
            let mut replay = 0u32;
            let result = unsafe {
                query(
                    federation.realms[realm].device.handle(),
                    handle,
                    &info,
                    &mut replay,
                )
            };
            if result != vk::Result::SUCCESS {
                return Err(Error::Vulkan {
                    call: "vkGetExecutionGraphPipelineNodeIndexAMDX",
                    source: result,
                });
            }
            nodes.insert(node.node_index, replay);
        }
        scene.execution_graph_nodes.insert(entry.id, nodes);
    }
    Ok(())
}

fn execute_core(
    capture: &Capture,
    options: &Options,
    probe: Option<Probe>,
) -> Result<(Replayer, crate::frame::Frame, Option<Vec<u8>>), Error> {
    let model = prepare_model(capture, options)?;
    let (replayer, bytes) = execute_core_with(capture, options, probe, None, &model)?;
    Ok((replayer, model, bytes))
}

fn verify_capture(capture: &Capture, options: &Options) -> Result<u32, Error> {
    if !capture.blockers.is_empty() {
        return Err(Error::UnsupportedCapture(capture.blockers.join("; ")));
    }
    let unknown_features = capture.unknown_features();
    if !unknown_features.is_empty() {
        return Err(Error::UnsupportedCapture(format!(
            "the captured device was created with feature structure type(s) {}, which godray cannot rebuild, so replay cannot reproduce the device",
            unknown_features
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        )));
    }
    capture
        .selected_frame(options.frame)
        .ok_or(match options.frame {
            Some(frame) => Error::MissingFrame { frame },
            None => Error::NoFrames,
        })
}

fn prepare_model(capture: &Capture, options: &Options) -> Result<crate::frame::Frame, Error> {
    let frame = verify_capture(capture, options)?;
    Ok(crate::frame::Frame::build(capture, frame)?)
}

fn execute_core_with(
    capture: &Capture,
    options: &Options,
    probe: Option<Probe>,
    provided_federation: Option<Arc<crate::federation::Federation>>,
    model: &crate::frame::Frame,
) -> Result<(Replayer, Option<Vec<u8>>), Error> {
    let frame = verify_capture(capture, options)?;
    let scan = crate::scan::FrameScan::load_with_model(capture, frame, model)?;
    let prestate = prestate_order(capture, frame, &scan.built(), &scan)?;
    verify_acceleration_structures(capture, &scan, &prestate)?;
    trace("create federation");
    let federation = match provided_federation {
        Some(federation) => {
            if let Some(validation) = &federation.validation {
                validation.clear();
            }
            federation
        }
        None => Arc::new(crate::federation::Federation::create_with_active(
            capture,
            options.validate,
            crate::device::Requirements {
                probe_features: probe.is_some(),
                profile_counters: options.profile_counters,
                logic_op: options.state.logic_op.is_some(),
                depth_bounds: options.state.depth_bounds.is_some()
                    && options.state.depth_test != Some(false),
                rasterizer_discard: options.state.rasterizer_discard.is_some(),
            },
            &crate::federation::used_devices(capture, model),
        )?),
    };
    trace("plan custom border colors");
    let mut warnings = capture.warnings.clone();
    warnings.extend(federation.warnings.iter().cloned());
    let mut capabilities = federation.capabilities.clone();
    let mut performance_query_locks = Vec::new();
    for entry in capture.objects.iter() {
        let Object::QueryPool(pool) = &entry.object else {
            continue;
        };
        if pool.kind != godray_model::vulkan::QueryKind::Performance
            || pool.performance_queue_family.is_none()
            || pool.performance_counters.is_empty()
        {
            continue;
        }
        let realm = federation.realm_of(capture, entry.id)?;
        if federation.realm(realm).performance_query_supported()
            && !performance_query_locks
                .iter()
                .any(|lock: &(usize, crate::realm::ProfilingLock)| lock.0 == realm)
        {
            match federation.realm(realm).acquire_profiling_lock() {
                Ok(Some(lock)) => performance_query_locks.push((realm, lock)),
                Ok(None) => {}
                Err(error) => {
                    federation.realm(realm).block_performance_query();
                    let message = format!(
                        "the replay device could not acquire the VK_KHR_performance_query profiling lock ({error}), so replay skips performance query pools and their commands while profile --counters still reports the captured counter results"
                    );
                    capabilities.push(CapabilityDiagnostic::degraded(
                        godray_core::GraphicsApi::Vulkan,
                        "performance-query",
                        "profiling-lock",
                        CapabilityAction::SkipQueries,
                        message.clone(),
                    ));
                    warnings.push(message);
                }
            }
        }
    }
    let _performance_query_locks = performance_query_locks;
    crate::bordercolor::plan_private(&federation, capture);
    trace("create scene");
    let mut scene = Scene::create(
        &federation,
        capture,
        frame,
        model,
        &mut warnings,
        &prestate.restored,
    )?;
    for entry in capture.objects.iter() {
        if !matches!(entry.object, Object::Buffer(_)) || !scene.contains(entry.id) {
            continue;
        }
        let Some(content) = capture.resource_content(frame, entry.id) else {
            continue;
        };
        let Some(end) = content.at(godray_model::vulkan::ContentStage::End) else {
            continue;
        };
        if content
            .at(godray_model::vulkan::ContentStage::Start)
            .is_some()
            || !end.is_complete()
            || scan.write_positions().contains_key(&entry.id)
            || scan.unpositioned_writers().contains(&entry.id)
        {
            continue;
        }
        let mut start = end.clone();
        start.stage = godray_model::vulkan::ContentStage::Start;
        scene.start_contents.insert(entry.id, start);
    }
    crate::overrides::apply_scene(&mut scene, &federation, capture, frame, &options.overrides)?;
    let pipeline_inputs = crate::pipeline::PipelineInputs::collect(&scene, capture)?;
    let mut compiling: Vec<(
        usize,
        std::thread::JoinHandle<Result<crate::pipeline::CompiledPipelines, Error>>,
    )> = Vec::new();
    if let Some(inputs) = pipeline_inputs {
        let grouped = crate::pipeline::split_by_realm(inputs, &scene, federation.realms.len())?;
        for (realm, inputs) in grouped {
            let compile_target = crate::pipeline::CompileTarget::of(federation.realm(realm))
                .with_state_override(options.state.clone());
            compiling.push((
                realm,
                std::thread::spawn(move || {
                    crate::pipeline::compile_pipelines(&inputs, &compile_target)
                }),
            ));
        }
    }
    let needs_early_compilation = probe.is_some()
        || !compiling.is_empty()
            && (capture_has_ray_tracing(capture) || capture_has_execution_graph(capture));
    if needs_early_compilation {
        for (_, worker) in std::mem::take(&mut compiling) {
            trace("join pipeline compilation");
            let compiled = worker
                .join()
                .expect("godray pipeline compilation thread must not panic")?;
            scene.adopt_pipelines(&compiled, capture, &federation)?;
        }
        if capture_has_execution_graph(capture) {
            adopt_execution_graph_nodes(&mut scene, capture, &federation)?;
        }
    }
    for (realm_index, realm) in federation.active_realms() {
        let (upload_queue, upload_family) = realm.upload_queue(capture, frame)?;
        realm.one_shot(upload_queue, upload_family, |command_buffer| {
            scene.transition_dummy(&realm.device, command_buffer, realm_index);
            Ok::<(), Error>(())
        })??;
    }
    let mut patcher = crate::patch::Patcher::build(capture, frame, &scene, &scan, model)?;
    trace("create descriptors");
    descriptor::create_descriptors(&mut scene, &federation, capture)?;
    let deferred_contents = crate::content::schedule_start_contents(capture, frame, model);
    trace("upload contents");
    let (transfers, multisample, content) = crate::content::upload(
        &mut scene,
        &federation,
        capture,
        frame,
        &mut warnings,
        &mut patcher,
        &deferred_contents,
    )?;
    if let Some(Probe::Mesh(_, Some(patch))) = probe {
        write_mesh_patch(&mut scene, &federation, capture, frame, patch)?;
    }
    trace("apply custom border colors");
    crate::bordercolor::apply_before(&federation, capture, frame)?;
    trace("apply descriptor heap writes");
    crate::hostdescriptor::apply_before(&federation, capture, &scene, frame)?;
    let pending_host_descriptors: Vec<godray_model::vulkan::HostDescriptorWrite> =
        crate::hostdescriptor::frame_writes(&capture.host_descriptor_writes, frame)
            .into_iter()
            .cloned()
            .collect();
    trace("upload host image copies");
    let pending_host_images: Vec<godray_model::vulkan::HostImageEvent> = capture
        .frame_ops_for(frame)
        .filter_map(|operation| match operation {
            crate::frame::FrameOp::HostImage(event) => Some(event.clone()),
            _ => None,
        })
        .collect();
    let remaining = options
        .boundary
        .map(|boundary| locate(model, boundary))
        .transpose()?;
    let variant = options
        .variant
        .map(|variant| variant_window(model, variant))
        .transpose()?;
    for (_, worker) in std::mem::take(&mut compiling) {
        trace("join pipeline compilation");
        let compiled = worker
            .join()
            .expect("godray pipeline compilation thread must not panic")?;
        scene.adopt_pipelines(&compiled, capture, &federation)?;
    }
    trace("create data graph sessions");
    scene.create_data_graph_sessions(&federation, capture, &mut warnings)?;
    trace("create indirect commands objects");
    scene.create_indirect_objects(capture)?;
    trace("reserve acceleration scratch");
    let scratch_realms =
        scratch_requirement(&scene, &federation, capture, &prestate.rebuild, &scan)?;
    for (realm, size) in scratch_realms {
        scene.reserve_scratch(federation.realm(realm), realm, size)?;
    }
    let profiler_count = federation.realms.len();
    let recording_realm = federation.active_indices().next().unwrap_or(0);
    let mut replayer = Replayer {
        transfers,
        scene,
        federation,
        recording_realm,
        warnings,
        capabilities,

        bound_layouts: HashMap::new(),
        bound_pipelines: HashMap::new(),
        state_override: options.state.clone(),
        secondaries: Vec::new(),
        secondary: SecondaryStats::default(),
        multisample,
        content,
        secondary_cache: HashMap::new(),
        secondary_generation: 0,
        command_buffer_count: 0,
        descriptor_sequence: 0,
        remaining,
        variant,
        truncated: false,
        patcher,
        active_attachments: BTreeSet::new(),
        in_rendering: false,
        suspended: None,
        open_queries: Vec::new(),
        skipped_query_commands: 0,
        builds: collect_builds(capture, &scan)?,
        scratch_mark: 0,
        pending_host_images,
        pending_host_descriptors,
        host_write_staging: Vec::new(),
        host_write_aliases: Vec::new(),
        ordinal: 0,
        profilers: (0..profiler_count).map(|_| None).collect(),
        profile_events: BTreeMap::new(),
        profile_data: None,
        discarded: model.discarded_subresources(),
        nondeterministic: BTreeMap::new(),
        nondeterministic_copies: Vec::new(),
        frame_resources: frame_resources(model),
        neutralized_events: BTreeSet::new(),
        host_joined: BTreeSet::new(),
        cross_joined: BTreeSet::new(),
        cross_signals: BTreeMap::new(),
        shader_windows: Vec::new(),
        trace_sbt: None,
        temporary_buffers: Vec::new(),
        edits: BTreeMap::new(),
        edits_active: false,
        gpa_samples: HashMap::new(),
        gpa_results_warned: false,
        deferred_contents,
    };
    replayer.mark_host_descriptor_spans(capture, frame);
    let instrumentation_realm = match probe {
        Some(probe) => match probe.instrumentation().modules.first() {
            Some(module) => replayer.federation.realm_of(capture, module.pipeline)?,
            None => 0,
        },
        None => 0,
    };
    let (instrumentation, extraction) = match probe {
        Some(probe) => {
            let instrumentation = probe.instrumentation();
            let state = crate::instrument::apply_instrumentation(
                &mut replayer.scene,
                replayer.federation.realm(instrumentation_realm),
                capture,
                instrumentation,
            )?;
            match probe {
                Probe::Shader(probe) => {
                    replayer.shader_windows.push(ShaderWindow {
                        binding: probe.binding.clone(),
                        start: probe.start,
                        end: probe.end,
                        push_constant: None,
                        active: false,
                    });
                    replayer.prepare_shader_sbt(capture, probe)?;
                }
                Probe::ShaderBatch(probe) => {
                    replayer
                        .shader_windows
                        .extend(probe.windows.iter().map(|window| ShaderWindow {
                            binding: window.binding.clone(),
                            start: window.start,
                            end: window.end,
                            push_constant: window.push_constant,
                            active: false,
                        }));
                }
                Probe::Mesh(instrumentation, _) => {
                    if let (Some(boundary), Some(module)) =
                        (options.boundary, instrumentation.modules.first())
                    {
                        let bind_point = match capture
                            .objects
                            .get(module.pipeline)
                            .map(|entry| &entry.object)
                        {
                            Some(godray_model::vulkan::Object::GraphicsPipeline(_)) => {
                                vk::PipelineBindPoint::GRAPHICS.as_raw() as u32
                            }
                            _ => {
                                return Err(Error::UnsupportedCapture(
                                    "mesh extraction of a shader object pipeline".to_owned(),
                                ));
                            }
                        };
                        let index = model
                            .events
                            .iter()
                            .position(|event| event.id.raw() == boundary.event)
                            .ok_or(Error::MissingEvent(boundary.event))?;
                        let end = model.events[index].command_end;
                        let start = model.events[..index]
                            .iter()
                            .map(|event| event.command_end)
                            .max()
                            .unwrap_or(0)
                            .min(end);
                        if start == end {
                            return Err(Error::UnsupportedCommand(
                                "mesh extraction of an event whose commands the frame model does not cover",
                            ));
                        }
                        replayer.shader_windows.push(ShaderWindow {
                            binding: crate::instrument::ShaderProbeBinding::Pipeline {
                                original: module.pipeline,
                                alternate: module.destination,
                                bind_point,
                            },
                            start,
                            end,
                            push_constant: None,
                            active: false,
                        });
                    }
                }
            }
            (Some(instrumentation), Some(state))
        }
        None => (None, None),
    };
    if !options.overrides.is_empty()
        && options.boundary.is_some()
        && options.overrides.edits().next().is_some()
    {
        return Err(Error::InvalidOverride(
            "content edits by event cannot be combined with a replay boundary".to_owned(),
        ));
    }
    replayer.prepare_edits(capture, frame, model, &options.overrides)?;
    trace("micromap prestate");
    replayer.execute_micromap_prestate(capture, frame)?;
    trace("acceleration prestate");
    replayer.execute_prestate(capture, frame, &prestate.rebuild)?;
    if !prestate.restored.is_empty() {
        replayer.warnings.push(format!(
            "restored {} acceleration structure(s) from their captured backing content because their pre-frame build inputs are not in the capture",
            prestate.restored.len()
        ));
    }
    trace("update pipeline indirect buffers");
    replayer.update_pipeline_indirect_buffers(capture, frame)?;
    trace("load sparse binds");
    let sparse_binds = sparse_binds(capture, frame);
    trace("execute");
    replayer.execute(
        capture,
        frame,
        &sparse_binds,
        model,
        options.profile,
        options.profile_counters,
    )?;
    let log_capacity = match probe {
        Some(Probe::ShaderBatch(batch)) => batch.log_capacity,
        _ => None,
    };
    let bytes = match (instrumentation, extraction) {
        (Some(instrumentation), Some(state)) => {
            check("vkDeviceWaitIdle", unsafe {
                replayer
                    .federation
                    .realm(instrumentation_realm)
                    .device
                    .device_wait_idle()
            })?;
            let size = instrumentation.size;
            let realm = replayer.federation.realm(instrumentation_realm);
            let bytes = match log_capacity {
                Some(capacity) => crate::instrument::read_log_output(realm, &state, capacity)?,
                None => crate::instrument::read_output(realm, &state, size)?,
            };
            crate::instrument::destroy_output(realm, state);
            Some(bytes)
        }
        _ => None,
    };
    Ok((replayer, bytes))
}

fn write_mesh_patch(
    scene: &mut Scene,
    federation: &crate::federation::Federation,
    capture: &Capture,
    frame: u32,
    patch: &crate::mesh::MeshPatch,
) -> Result<(), Error> {
    for write in &patch.writes {
        let held = match capture.objects.get(write.buffer).map(|entry| &entry.object) {
            Some(godray_model::vulkan::Object::Buffer(buffer)) => buffer.size,
            _ => {
                return Err(Error::MissingObject(write.buffer.raw()));
            }
        };
        let needed = write.bytes.len() as u64;
        if write
            .offset
            .checked_add(needed)
            .is_none_or(|end| end > held)
        {
            return Err(Error::BufferRange {
                id: write.buffer.raw(),
                limit: held,
                size: needed,
                offset: write.offset,
            });
        }
        let target = scene.buffer(write.buffer)?;
        let context = federation.object_realm(capture, write.buffer)?;
        let (queue, family) = context.upload_queue(capture, frame)?;
        let staging = crate::content::create_staging(context, write.bytes.len() as u64)?;
        let pointer = check("vkMapMemory", unsafe {
            context.device.map_memory(
                staging.memory,
                0,
                write.bytes.len() as u64,
                vk::MemoryMapFlags::empty(),
            )
        })?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                write.bytes.as_ptr(),
                pointer.cast::<u8>(),
                write.bytes.len(),
            );
            context.device.unmap_memory(staging.memory);
        }
        context.one_shot(queue, family, |command_buffer| {
            let region = vk::BufferCopy::default()
                .src_offset(0)
                .dst_offset(write.offset)
                .size(write.bytes.len() as u64);
            unsafe {
                context
                    .device
                    .cmd_copy_buffer(command_buffer, staging.buffer, target, &[region])
            };
            let barrier = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
            unsafe {
                context.device.cmd_pipeline_barrier(
                    command_buffer,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[barrier],
                    &[],
                    &[],
                )
            };
            Ok::<(), Error>(())
        })??;
        unsafe {
            context.device.destroy_buffer(staging.buffer, None);
            context.device.free_memory(staging.memory, None);
        }
    }
    Ok(())
}

fn frame_resources(model: &crate::frame::Frame) -> BTreeSet<ObjectId> {
    let mut resources = BTreeSet::new();
    for event in &model.events {
        if event.kind == crate::frame::EventKind::Snapshot {
            continue;
        }
        for edge in event.all_edges() {
            if !edge.resource.is_none() {
                resources.insert(edge.resource);
            }
        }
        for attachment in &event.attachments {
            if !attachment.image.is_none() {
                resources.insert(attachment.image);
            }
        }
        if let Some(target) = event.depth_target
            && !target.is_none()
        {
            resources.insert(target);
        }
        for target in &event.targets {
            if !target.is_none() {
                resources.insert(*target);
            }
        }
    }
    resources
}
fn profile_events(model: &crate::frame::Frame) -> BTreeMap<u32, ProfileEvent> {
    let mut events = BTreeMap::new();
    for event in &model.events {
        if event.command_end == 0 {
            continue;
        }
        if !matches!(
            event.kind,
            crate::frame::EventKind::Pass
                | crate::frame::EventKind::Draw
                | crate::frame::EventKind::Dispatch
                | crate::frame::EventKind::Copy
                | crate::frame::EventKind::Clear
        ) {
            continue;
        }
        events.insert(
            event.command_end - 1,
            ProfileEvent {
                event: event.id.raw(),
                kind: event.kind,
                views: event.view_mask.count_ones().max(1),
            },
        );
    }
    events
}

fn profile_kind(kind: crate::frame::EventKind) -> Option<godray_model::profile::ProfileKind> {
    use godray_model::profile::ProfileKind;
    match kind {
        crate::frame::EventKind::Pass => Some(ProfileKind::Pass),
        crate::frame::EventKind::Draw => Some(ProfileKind::Draw),
        crate::frame::EventKind::Dispatch => Some(ProfileKind::Dispatch),
        crate::frame::EventKind::Copy => Some(ProfileKind::Copy),
        crate::frame::EventKind::Clear => Some(ProfileKind::Clear),
        _ => None,
    }
}

fn profile_report(model: &crate::frame::Frame, data: crate::profile::ProfileData) -> Profile {
    let samples: BTreeMap<u32, crate::profile::Sample> = data
        .samples
        .into_iter()
        .map(|sample| (sample.event, sample))
        .collect();
    let mut diagnostics = data.diagnostics;
    let mut spans = Vec::new();
    for event in model.events.iter() {
        if event.command_end == 0 {
            continue;
        }
        let Some(kind) = profile_kind(event.kind) else {
            continue;
        };
        let sample = samples.get(&event.id.raw());
        let nanos = sample.and_then(|sample| sample.nanos);
        let counters = sample
            .map(|sample| sample.counters.clone())
            .unwrap_or_default();
        let pass = event.pass.map(|(pass, _)| model.events[pass].id.raw());
        spans.push(ProfileSpan {
            event: event.id.raw(),
            kind,
            depth: event.depth,
            pass,
            label: event.label.clone(),
            nanos,
            counters,
        });
    }
    let counters_requested = data.captured.is_some();
    if let Some(captured) = data.captured {
        attach_captured_counters(&mut spans, &captured, &mut diagnostics);
    }
    let mut profile = Profile::new(spans);
    if counters_requested && profile.spans.iter().all(|span| span.counters.is_empty()) {
        diagnostics.push(
            "profile --counters found no counters for this frame; the device or queue family may not support the requested counters".to_owned(),
        );
    }
    profile.diagnostics.extend(diagnostics);
    profile
}

fn attach_captured_counters(
    spans: &mut [ProfileSpan],
    captured: &crate::frame::counters::CapturedCounters,
    diagnostics: &mut Vec<String>,
) {
    let index_by_event: BTreeMap<u32, usize> = spans
        .iter()
        .enumerate()
        .map(|(index, span)| (span.event, index))
        .collect();
    for sample in &captured.samples {
        let events: Vec<usize> = sample
            .begin_event
            .map(|begin| {
                let end = sample.end_event.unwrap_or(begin);
                spans
                    .iter()
                    .enumerate()
                    .filter(|(_, span)| {
                        span.kind != godray_model::profile::ProfileKind::Pass
                            && span.event >= begin
                            && span.event <= end
                    })
                    .map(|(index, _)| index)
                    .collect()
            })
            .unwrap_or_default();
        let target = match events.as_slice() {
            [only] => Some(*only),
            _ => sample
                .pass
                .and_then(|pass| index_by_event.get(&pass).copied())
                .or_else(|| events.first().copied()),
        };
        match target {
            Some(index) => crate::frame::counters::merge_span_counters(
                &mut spans[index].counters,
                &sample.counters,
            ),
            None => diagnostics.push(format!(
                "captured counters from {} do not overlap any profiled pass or event",
                sample.label
            )),
        }
    }
    for diagnostic in &captured.diagnostics {
        if !diagnostics.contains(diagnostic) {
            diagnostics.push(diagnostic.clone());
        }
    }
}

#[derive(Clone, Debug)]
struct ShaderWindow {
    binding: crate::instrument::ShaderProbeBinding,
    start: u32,
    end: u32,
    push_constant: Option<crate::instrument::ShaderProbePushConstant>,
    active: bool,
}

#[derive(Clone, Copy, Debug)]
struct VariantWindow {
    kind: crate::frame::history::VariantKind,
    start: u32,
    end: u32,
    bound: Option<ObjectId>,
}

fn variant_window(model: &crate::frame::Frame, variant: Variant) -> Result<VariantWindow, Error> {
    let index = model
        .events
        .iter()
        .position(|event| event.id.raw() == variant.event)
        .ok_or(Error::MissingEvent(variant.event))?;
    let end = model.events[index].command_end;
    let start = model.events[..index]
        .iter()
        .map(|event| event.command_end)
        .max()
        .unwrap_or(0)
        .min(end);
    if start == end {
        return Err(Error::UnsupportedCommand(
            "a pipeline variant of an event whose commands the frame model does not cover",
        ));
    }
    Ok(VariantWindow {
        kind: variant.kind,
        start,
        end,
        bound: None,
    })
}

fn locate(model: &crate::frame::Frame, boundary: Boundary) -> Result<Remaining, Error> {
    let event = model
        .events
        .iter()
        .find(|event| event.id.raw() == boundary.event)
        .ok_or(Error::MissingEvent(boundary.event))?;
    if event.depth != boundary.depth {
        return Err(Error::BoundaryDepth {
            event: boundary.event,
            expected: event.depth,
            given: boundary.depth,
        });
    }
    Ok(Remaining {
        commands: boundary.probe.unwrap_or(event.command_end) as usize,
    })
}

fn sparse_binds(capture: &Capture, frame: u32) -> Vec<godray_model::vulkan::SparseBind> {
    capture
        .frame_ops_for(frame)
        .filter_map(|operation| match operation {
            crate::frame::FrameOp::SparseBind(bind) => Some(bind.clone()),
            _ => None,
        })
        .collect()
}

struct Replayer {
    nondeterministic_copies: Vec<NondeterministicCopy>,
    transfers: Vec<Option<crate::transfer::Transfer>>,
    scene: Scene,
    federation: Arc<crate::federation::Federation>,
    recording_realm: usize,
    warnings: Vec<String>,
    capabilities: Vec<CapabilityDiagnostic>,
    bound_layouts: HashMap<vk::CommandBuffer, vk::PipelineLayout>,
    bound_pipelines: HashMap<(vk::CommandBuffer, u32), ObjectId>,
    state_override: godray_model::StateOverride,
    secondaries: Vec<(u32, usize, vk::CommandBuffer)>,
    secondary: SecondaryStats,
    multisample: crate::multisample::MultisampleStats,
    content: crate::content::ContentStats,
    secondary_cache: HashMap<SecondaryKey, vk::CommandBuffer>,
    secondary_generation: u64,
    command_buffer_count: usize,
    descriptor_sequence: u64,
    remaining: Option<Remaining>,
    variant: Option<VariantWindow>,
    shader_windows: Vec<ShaderWindow>,
    truncated: bool,
    patcher: crate::patch::Patcher,
    active_attachments: BTreeSet<ObjectId>,
    in_rendering: bool,
    suspended: Option<SuspendedInstance>,
    open_queries: Vec<(vk::CommandBuffer, vk::QueryPool, u32)>,
    skipped_query_commands: usize,
    builds: HashMap<ObjectId, AccelerationStructureBuild>,
    scratch_mark: u64,
    pending_host_images: Vec<godray_model::vulkan::HostImageEvent>,
    pending_host_descriptors: Vec<godray_model::vulkan::HostDescriptorWrite>,
    host_write_staging: Vec<HostWriteStaging>,
    host_write_aliases: Vec<(usize, vk::Buffer)>,
    ordinal: u32,
    profilers: Vec<Option<crate::profile::Profiler>>,
    profile_events: BTreeMap<u32, ProfileEvent>,
    profile_data: Option<crate::profile::ProfileData>,
    discarded: BTreeSet<(ObjectId, godray_image::ImageAspect, u32, u32)>,
    nondeterministic: BTreeMap<ObjectId, Vec<crate::patch::Span>>,
    frame_resources: BTreeSet<ObjectId>,
    neutralized_events: BTreeSet<ObjectId>,
    host_joined: BTreeSet<usize>,
    cross_joined: BTreeSet<usize>,
    cross_signals: BTreeMap<ObjectId, BTreeSet<usize>>,
    trace_sbt: Option<TraceSbt>,
    temporary_buffers: Vec<TemporaryBuffer>,
    edits: BTreeMap<u32, Vec<PreparedEdit>>,
    edits_active: bool,
    gpa_samples: HashMap<(ObjectId, u32), u32>,
    gpa_results_warned: bool,
    deferred_contents: crate::content::DeferredStartContents,
}

#[derive(Clone, Copy)]
struct NondeterministicCopy {
    source: ObjectId,
    source_offset: u64,
    destination: ObjectId,
    destination_offset: u64,
    size: u64,
}

enum PreparedEditKind {
    Buffer { size: u64 },
    Image { layers: Vec<PreparedEditLayer> },
}

struct PreparedEditLayer {
    meta: godray_model::vulkan::ContentLayer,
    geometry: crate::content::LayerGeometry,
    staging_offset: u64,
}

struct PreparedEdit {
    event: u32,
    resource: ObjectId,
    realm: usize,
    staging: vk::Buffer,
    kind: PreparedEditKind,
}

struct TemporaryBuffer {
    realm: usize,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

#[derive(Clone, Copy, Default)]
struct NvSbtRegion {
    buffer: vk::Buffer,
    offset: vk::DeviceSize,
    stride: vk::DeviceSize,
}

struct TraceSbt {
    regions: [vk::StridedDeviceAddressRegionKHR; 4],
    nv_regions: [NvSbtRegion; 4],
    indirect2: Option<vk::DeviceAddress>,
}

impl Replayer {
    fn realm(&self) -> &crate::realm::Realm {
        self.federation.realm(self.recording_realm)
    }

    fn apply_bound_pipeline_state_override(
        &self,
        buffer: vk::CommandBuffer,
        bind_point: vk::PipelineBindPoint,
    ) -> Result<(), Error> {
        if bind_point != vk::PipelineBindPoint::GRAPHICS {
            return Ok(());
        }
        let Some(discard) = self.state_override.rasterizer_discard else {
            return Ok(());
        };
        let Some(set) = self.realm().optional.set_rasterizer_discard_enable else {
            return Err(Error::UnsupportedCommand(
                "dynamic rasterizer discard enable",
            ));
        };
        unsafe { set(buffer, vk::Bool32::from(discard)) };
        Ok(())
    }

    fn prepare_edits(
        &mut self,
        capture: &Capture,
        frame: u32,
        model: &crate::frame::Frame,
        overrides: &crate::overrides::Overrides,
    ) -> Result<(), Error> {
        for (event, resource, bytes) in overrides.edits() {
            let index = model
                .events
                .iter()
                .position(|candidate| candidate.id.raw() == event)
                .ok_or(Error::MissingEvent(event))?;
            let ordinal = edit_ordinal(&model.events, index, resource, event)?;
            let entry = capture
                .objects
                .get(resource)
                .ok_or(Error::MissingObject(resource.raw()))?;
            let realm = self.scene.owner(resource)?;
            let context = self.federation.realm(realm);
            let (kind, staging_buffer) = match &entry.object {
                Object::Buffer(buffer) => {
                    if bytes.len() as u64 != buffer.size {
                        return Err(Error::InvalidOverride(format!(
                            "buffer {} edit at event {event} carries {} bytes, but the buffer holds {} bytes",
                            resource.raw(),
                            bytes.len(),
                            buffer.size
                        )));
                    }
                    if !buffer
                        .contains_usage(u64::from(vk::BufferUsageFlags::TRANSFER_DST.as_raw()))
                    {
                        return Err(Error::InvalidOverride(format!(
                            "buffer {} lacks TRANSFER_DST usage, so replay cannot inject content at event {event}",
                            resource.raw()
                        )));
                    }
                    let staging =
                        crate::content::create_staging(context, (bytes.len() as u64).max(1))?;
                    write_mapped(context, staging.memory, &[(0, bytes)])?;
                    let kind = PreparedEditKind::Buffer {
                        size: bytes.len() as u64,
                    };
                    self.temporary_buffers.push(TemporaryBuffer {
                        realm,
                        buffer: staging.buffer,
                        memory: staging.memory,
                    });
                    (kind, staging.buffer)
                }
                Object::Image(image) => {
                    if image.usage & u64::from(vk::ImageUsageFlags::TRANSFER_DST.as_raw()) == 0 {
                        return Err(Error::InvalidOverride(format!(
                            "image {} lacks TRANSFER_DST usage, so replay cannot inject content at event {event}",
                            resource.raw()
                        )));
                    }
                    let base = capture
                        .resource_content(frame, resource)
                        .and_then(|content| {
                            content
                                .at(godray_model::vulkan::ContentStage::Start)
                                .or_else(|| content.at(godray_model::vulkan::ContentStage::End))
                        });
                    let snapshot = crate::overrides::override_content(
                        resource,
                        &entry.object,
                        base,
                        bytes.to_vec(),
                    )?;
                    let snapshot = self.scene.convert_content(resource, &snapshot)?;
                    let godray_model::vulkan::Content::Image {
                        format,
                        extent,
                        layers,
                        ..
                    } = snapshot.content
                    else {
                        return Err(Error::InvalidOverride(format!(
                            "image {} edit carries no image content",
                            resource.raw()
                        )));
                    };
                    let mut total = 0u64;
                    let mut prepared = Vec::with_capacity(layers.len());
                    let mut writes: Vec<(u64, Vec<u8>)> = Vec::with_capacity(layers.len());
                    for mut layer in layers {
                        let geometry =
                            crate::content::layer_geometry(resource, format, extent, &layer)?;
                        let offset = crate::content::align(total);
                        total = offset
                            .checked_add(layer.data.len() as u64)
                            .ok_or(Error::MemoryType)?;
                        let data = std::mem::take(&mut layer.data);
                        writes.push((offset, data));
                        prepared.push(PreparedEditLayer {
                            meta: layer,
                            geometry,
                            staging_offset: offset,
                        });
                    }
                    let staging = crate::content::create_staging(context, total.max(1))?;
                    let mapped: Vec<(u64, &[u8])> = writes
                        .iter()
                        .map(|(offset, data)| (*offset, data.as_slice()))
                        .collect();
                    write_mapped(context, staging.memory, &mapped)?;
                    self.temporary_buffers.push(TemporaryBuffer {
                        realm,
                        buffer: staging.buffer,
                        memory: staging.memory,
                    });
                    (PreparedEditKind::Image { layers: prepared }, staging.buffer)
                }
                _ => {
                    return Err(Error::InvalidOverride(format!(
                        "resource {} is not a buffer or image",
                        resource.raw()
                    )));
                }
            };
            self.edits_active = true;
            self.edits.entry(ordinal).or_default().push(PreparedEdit {
                event,
                resource,
                realm,
                staging: staging_buffer,
                kind,
            });
        }
        Ok(())
    }

    fn record_edits(
        &mut self,
        buffer: vk::CommandBuffer,
        ordinal: u32,
        inside_pass: bool,
    ) -> Result<(), Error> {
        let Some(items) = self.edits.remove(&ordinal) else {
            return Ok(());
        };
        if inside_pass {
            return Err(Error::UnsupportedCapture(format!(
                "content edit at command {ordinal} lies inside a render pass instance"
            )));
        }
        for edit in items {
            if edit.realm != self.recording_realm {
                return Err(Error::UnsupportedCapture(format!(
                    "content edit of resource {} at event {} targets a resource on another device realm",
                    edit.resource.raw(),
                    edit.event
                )));
            }
            match edit.kind {
                PreparedEditKind::Buffer { size } => {
                    if size == 0 {
                        continue;
                    }
                    let target = self.scene.buffer(edit.resource)?;
                    let device = &self.federation.realm(edit.realm).device;
                    let before = vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
                    unsafe {
                        device.cmd_pipeline_barrier(
                            buffer,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &[before],
                            &[],
                            &[],
                        );
                    }
                    let region = vk::BufferCopy::default()
                        .src_offset(0)
                        .dst_offset(0)
                        .size(size);
                    unsafe {
                        device.cmd_copy_buffer(buffer, edit.staging, target, &[region]);
                    }
                    let after = vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                        );
                    unsafe {
                        device.cmd_pipeline_barrier(
                            buffer,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &[after],
                            &[],
                            &[],
                        );
                    }
                }
                PreparedEditKind::Image { layers } => {
                    let image = *self
                        .scene
                        .images
                        .get(&edit.resource)
                        .ok_or(Error::MissingObject(edit.resource.raw()))?;
                    let device = &self.federation.realm(edit.realm).device;
                    for layer in layers {
                        let range = SubresourceRange {
                            aspect: aspect_flag(layer.meta.aspect),
                            base_mip_level: layer.meta.mip_level,
                            level_count: 1,
                            base_array_layer: layer.meta.array_layer,
                            layer_count: 1,
                        };
                        let original = self.scene.layout_of(edit.resource, &range);
                        self.scene.ensure_layout(
                            device,
                            buffer,
                            edit.resource,
                            &range,
                            vk::ImageLayout::TRANSFER_DST_OPTIMAL.as_raw() as u32,
                        )?;
                        let region = crate::content::upload_region(
                            &layer.meta,
                            layer.staging_offset,
                            layer.geometry,
                        );
                        unsafe {
                            device.cmd_copy_buffer_to_image(
                                buffer,
                                edit.staging,
                                image,
                                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                                &[region],
                            );
                        }
                        if original != vk::ImageLayout::UNDEFINED.as_raw() as u32
                            && original != vk::ImageLayout::PREINITIALIZED.as_raw() as u32
                        {
                            self.scene.ensure_layout(
                                device,
                                buffer,
                                edit.resource,
                                &range,
                                original,
                            )?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn prepare_shader_sbt(
        &mut self,
        capture: &Capture,
        probe: &crate::instrument::ShaderProbe,
    ) -> Result<(), Error> {
        let crate::instrument::ShaderProbeBinding::Pipeline {
            original,
            alternate,
            bind_point,
        } = &probe.binding
        else {
            return Ok(());
        };
        if *bind_point != RAY_TRACING_BIND_POINT {
            return Ok(());
        }
        let Some(Object::RayTracingPipeline(pipeline)) =
            capture.objects.get(*original).map(|entry| &entry.object)
        else {
            return Err(Error::MissingObject(original.raw()));
        };
        let original_handles = self
            .scene
            .ray_tracing_handles
            .get(original)
            .cloned()
            .ok_or(Error::MissingShaderGroupHandles(*original))?;
        let alternate_handles = self
            .scene
            .ray_tracing_handles
            .get(alternate)
            .cloned()
            .ok_or(Error::MissingShaderGroupHandles(*alternate))?;
        let pipeline_layout = crate::frame::raytracing::layout(capture, pipeline)
            .map_err(|error| Error::UnsupportedCapture(error.to_string()))?;
        let group_count = pipeline_layout.groups.len();
        let expected = group_count * original_handles.handle_size;
        if group_count == 0
            || original_handles.handle_size == 0
            || alternate_handles.handle_size != original_handles.handle_size
            || original_handles.captured.len() != expected
            || original_handles.replay.len() != expected
            || alternate_handles.captured.len() != expected
            || alternate_handles.replay.len() != expected
        {
            return Err(Error::MissingShaderGroupHandles(*original));
        }
        let target = trace_command_target(capture, probe.command)?;
        let mut regions = [empty_sbt_region(); 4];
        let mut nv_regions = [NvSbtRegion::default(); 4];
        for (index, region) in target.regions.iter().enumerate() {
            if region.buffer.is_none() || region.size == 0 {
                continue;
            }
            let data = {
                let snapshot = self
                    .scene
                    .start_contents
                    .get(&region.buffer)
                    .ok_or(Error::IncompleteContent(region.buffer))?;
                let Content::Buffer { data, .. } = &snapshot.content else {
                    return Err(Error::UnsupportedCapture(format!(
                        "shader binding table buffer #{} holds no buffer start content",
                        region.buffer.raw()
                    )));
                };
                data.clone()
            };
            let patched = self.patcher.patched_content(region.buffer, &data)?;
            let slice = alternate_sbt_region(
                region,
                &data,
                &patched,
                &original_handles,
                &alternate_handles,
            )?;
            let realm = self.scene.owner(region.buffer)?;
            let context = self.federation.realm(realm);
            let alignment = context.ray_tracing_base_alignment.max(1);
            let (buffer, memory, address) = create_host_device_buffer(
                context,
                &slice,
                alignment,
                vk::BufferUsageFlags::SHADER_BINDING_TABLE_KHR,
            )?;
            self.temporary_buffers.push(TemporaryBuffer {
                realm,
                buffer,
                memory,
            });
            regions[index] = vk::StridedDeviceAddressRegionKHR {
                device_address: address,
                stride: region.stride,
                size: region.size,
            };
            nv_regions[index] = NvSbtRegion {
                buffer,
                offset: 0,
                stride: region.stride,
            };
        }
        let indirect2 = if let Some(dispatch) = target.indirect2 {
            let declaration = capture
                .indirect2_layouts
                .get(&probe.command)
                .ok_or_else(|| {
                    Error::UnsupportedCapture(
                        "the traced indirect ray dispatch carries no captured shader binding table declaration"
                            .to_owned(),
                    )
                })?;
            let data = {
                let snapshot = self
                    .scene
                    .start_contents
                    .get(&dispatch.buffer)
                    .ok_or(Error::IncompleteContent(dispatch.buffer))?;
                let Content::Buffer { data, .. } = &snapshot.content else {
                    return Err(Error::UnsupportedCapture(format!(
                        "indirect ray dispatch buffer #{} holds no buffer start content",
                        dispatch.buffer.raw()
                    )));
                };
                data.clone()
            };
            let patched = self.patcher.patched_content(dispatch.buffer, &data)?;
            let start = usize::try_from(dispatch.offset).map_err(|_| {
                Error::UnsupportedCapture(
                    "indirect ray dispatch offset exceeds this host".to_owned(),
                )
            })?;
            let end = start
                .checked_add(godray_model::vulkan::INDIRECT2_BYTES as usize)
                .ok_or_else(|| {
                    Error::UnsupportedCapture(
                        "indirect ray dispatch range overflows its buffer".to_owned(),
                    )
                })?;
            let mut bytes = patched
                .get(start..end)
                .ok_or_else(|| {
                    Error::UnsupportedCapture(format!(
                        "indirect ray dispatch buffer #{} holds no complete {}-byte dispatch structure",
                        dispatch.buffer.raw(),
                        godray_model::vulkan::INDIRECT2_BYTES
                    ))
                })?
                .to_vec();
            for (index, declared) in declaration.regions().iter().enumerate() {
                if declared.buffer.is_none() || declared.size == 0 {
                    continue;
                }
                let offset = INDIRECT2_ADDRESS_OFFSETS[index];
                if offset + 8 > bytes.len() {
                    return Err(Error::UnsupportedCapture(
                        "indirect ray dispatch structure is shorter than its region addresses"
                            .to_owned(),
                    ));
                }
                bytes[offset..offset + 8]
                    .copy_from_slice(&regions[index].device_address.to_le_bytes());
            }
            let realm = self.scene.owner(dispatch.buffer)?;
            let context = self.federation.realm(realm);
            let (buffer, memory, address) =
                create_host_device_buffer(context, &bytes, 8, vk::BufferUsageFlags::empty())?;
            self.temporary_buffers.push(TemporaryBuffer {
                realm,
                buffer,
                memory,
            });
            Some(address)
        } else {
            None
        };
        self.trace_sbt = Some(TraceSbt {
            regions,
            nv_regions,
            indirect2,
        });
        Ok(())
    }

    fn nv_trace_regions(&self, regions: &[SbtRegion; 4]) -> Result<[NvSbtRegion; 4], Error> {
        if self.shader_windows.iter().any(|window| window.active)
            && let Some(sbt) = &self.trace_sbt
        {
            return Ok(sbt.nv_regions);
        }
        let mut out = [NvSbtRegion::default(); 4];
        for (index, region) in regions.iter().enumerate() {
            if region.buffer.is_none() {
                continue;
            }
            let buffer = *self
                .scene
                .buffers
                .get(&region.buffer)
                .ok_or(Error::MissingObject(region.buffer.raw()))?;
            out[index] = NvSbtRegion {
                buffer,
                offset: region.offset,
                stride: region.stride,
            };
        }
        Ok(out)
    }

    fn trace_regions(
        &self,
        raygen: &SbtRegion,
        miss: &SbtRegion,
        hit: &SbtRegion,
        callable: &SbtRegion,
    ) -> Result<[vk::StridedDeviceAddressRegionKHR; 4], Error> {
        if self.shader_windows.iter().any(|window| window.active)
            && let Some(sbt) = &self.trace_sbt
        {
            return Ok(sbt.regions);
        }
        Ok([
            self.stride_region(raygen)?,
            self.stride_region(miss)?,
            self.stride_region(hit)?,
            self.stride_region(callable)?,
        ])
    }

    fn trace_indirect2_address(
        &self,
        dispatch: godray_model::vulkan::BufferSlice,
    ) -> Result<vk::DeviceAddress, Error> {
        if self.shader_windows.iter().any(|window| window.active)
            && let Some(sbt) = &self.trace_sbt
        {
            return sbt.indirect2.ok_or_else(|| {
                Error::UnsupportedCapture(
                    "ray tracing shader trace lost its indirect dispatch buffer".to_owned(),
                )
            });
        }
        Ok(self.scene.buffer_address(dispatch.buffer)? + dispatch.offset)
    }
}

const INDIRECT2_ADDRESS_OFFSETS: [usize; 4] = [0, 16, 40, 64];

struct TraceTarget {
    regions: [SbtRegion; 4],
    indirect2: Option<godray_model::vulkan::BufferSlice>,
}

fn empty_sbt_region() -> vk::StridedDeviceAddressRegionKHR {
    vk::StridedDeviceAddressRegionKHR {
        device_address: 0,
        stride: 0,
        size: 0,
    }
}

fn trace_command_target(capture: &Capture, key: (u32, u32)) -> Result<TraceTarget, Error> {
    let mut stream = capture.command_stream(key.0)?;
    let mut index = 0u32;
    while let Some(command) = stream.next_command() {
        let command = command?;
        if index == key.1 {
            return match &*command {
                Command::TraceRays {
                    raygen,
                    miss,
                    hit,
                    callable,
                    ..
                }
                | Command::TraceRaysNv {
                    raygen,
                    miss,
                    hit,
                    callable,
                    ..
                }
                | Command::TraceRaysIndirect {
                    raygen,
                    miss,
                    hit,
                    callable,
                    ..
                } => Ok(TraceTarget {
                    regions: [*raygen, *miss, *hit, *callable],
                    indirect2: None,
                }),
                Command::TraceRaysIndirect2 { dispatch } => {
                    let declaration = capture
                        .indirect2_layouts
                        .get(&key)
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(
                                "the traced indirect ray dispatch carries no captured shader binding table declaration"
                                    .to_owned(),
                            )
                        })?;
                    if dispatch.buffer.is_none() {
                        return Err(Error::UnsupportedCapture(
                            "the traced indirect ray dispatch reads a null dispatch address"
                                .to_owned(),
                        ));
                    }
                    Ok(TraceTarget {
                        regions: declaration.regions(),
                        indirect2: Some(*dispatch),
                    })
                }
                _ => Err(Error::UnsupportedCapture(
                    "shader trace of a ray tracing event whose command is not vkCmdTraceRaysKHR, vkCmdTraceRaysNV, vkCmdTraceRaysIndirectKHR or vkCmdTraceRaysIndirect2KHR"
                        .to_owned(),
                )),
            };
        }
        index = index.saturating_add(1);
    }
    Err(Error::UnsupportedCapture(format!(
        "recording {} does not hold command {} traced by the shader trace",
        key.0, key.1
    )))
}

fn alternate_sbt_region(
    region: &SbtRegion,
    captured: &[u8],
    patched: &[u8],
    original: &crate::object::RayTracingHandles,
    alternate: &crate::object::RayTracingHandles,
) -> Result<Vec<u8>, Error> {
    let offset = usize::try_from(region.offset).map_err(|_| {
        Error::UnsupportedCapture(format!(
            "shader binding table region of buffer #{} starts beyond this host",
            region.buffer.raw()
        ))
    })?;
    let size = usize::try_from(region.size).map_err(|_| {
        Error::UnsupportedCapture(format!(
            "shader binding table region of buffer #{} is larger than this host",
            region.buffer.raw()
        ))
    })?;
    let end = offset.checked_add(size).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "shader binding table region of buffer #{} overflows its own byte space",
            region.buffer.raw()
        ))
    })?;
    if end > patched.len() || end > captured.len() {
        return Err(Error::UnsupportedCapture(format!(
            "shader binding table region of buffer #{} reaches byte {end}, beyond the {} captured bytes",
            region.buffer.raw(),
            captured.len()
        )));
    }
    let handle_size = original.handle_size;
    let mut slice = patched[offset..end].to_vec();
    let mut record = 0u64;
    loop {
        let local = usize::try_from(record).map_err(|_| {
            Error::UnsupportedCapture(format!(
                "shader binding table region of buffer #{} reaches beyond this host",
                region.buffer.raw()
            ))
        })?;
        if local >= size || local + handle_size > slice.len() {
            break;
        }
        let absolute = offset + local;
        let handle = &captured[absolute..absolute + handle_size];
        let matching: Vec<usize> = original
            .captured
            .chunks_exact(handle_size)
            .enumerate()
            .filter_map(|(index, chunk)| (chunk == handle).then_some(index))
            .collect();
        if let Some(first) = matching.first().copied() {
            let start = first * handle_size;
            let replacement = &alternate.replay[start..start + handle_size];
            if matching.iter().any(|index| {
                let start = index * handle_size;
                &alternate.replay[start..start + handle_size] != replacement
            }) {
                return Err(Error::UnsupportedCapture(format!(
                    "shader binding table handle matches shader groups {:?} whose instrumented handles differ, so replay cannot isolate the targeted shader group",
                    matching
                )));
            }
            slice[local..local + handle_size].copy_from_slice(replacement);
        }
        if region.stride == 0 {
            break;
        }
        record = record.checked_add(region.stride).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "shader binding table region of buffer #{} overflows its own stride",
                region.buffer.raw()
            ))
        })?;
    }
    Ok(slice)
}

fn edit_ordinal(
    events: &[crate::frame::Event],
    index: usize,
    resource: ObjectId,
    event_id: u32,
) -> Result<u32, Error> {
    let event = &events[index];
    if event.command.is_none() {
        return Err(Error::UnsupportedCapture(format!(
            "event {event_id} has no recorded command that replay could inject content before"
        )));
    }
    let target = event.command_end.checked_sub(1).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "event {event_id} has no command ordinal that replay could inject content before"
        ))
    })?;
    let mut pass = None;
    let mut current = Some(index);
    while let Some(candidate) = current {
        if events[candidate].kind == crate::frame::EventKind::Pass {
            pass = Some(candidate);
        }
        current = events[candidate].parent;
    }
    let injection = match pass {
        Some(candidate) => events[candidate]
            .command_end
            .checked_sub(1)
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "the render pass enclosing event {event_id} has no command ordinal"
                ))
            })?,
        None => target,
    };
    if injection == target
        && event.kind == crate::frame::EventKind::Pass
        && event_writes_resource(event, resource)
    {
        return Err(Error::UnsupportedCapture(format!(
            "resource {} is an attachment of the render pass event {event_id}, so replay cannot inject its content outside the pass",
            resource.raw()
        )));
    }
    if injection < target {
        for candidate in events {
            let Some(ordinal) = candidate.command_end.checked_sub(1) else {
                continue;
            };
            if ordinal < injection || ordinal >= target {
                continue;
            }
            if event_writes_resource(candidate, resource) {
                if candidate.kind == crate::frame::EventKind::Pass {
                    return Err(Error::UnsupportedCapture(format!(
                        "resource {} is an attachment of the render pass containing event {event_id}, so replay cannot inject its content outside the pass",
                        resource.raw()
                    )));
                }
                return Err(Error::UnsupportedCapture(format!(
                    "resource {} is written between the injection point and event {event_id}, so replay cannot inject its content at that event",
                    resource.raw()
                )));
            }
        }
    }
    Ok(injection)
}

fn event_writes_resource(event: &crate::frame::Event, resource: ObjectId) -> bool {
    event
        .all_edges()
        .any(|edge| edge.resource == resource && edge.access.writes())
        || event
            .attachments
            .iter()
            .any(|attachment| attachment.image == resource || attachment.resolve == Some(resource))
        || event.targets.contains(&resource)
        || event.depth_target == Some(resource)
}

fn write_mapped(
    context: &crate::context::Context,
    memory: vk::DeviceMemory,
    writes: &[(u64, &[u8])],
) -> Result<(), Error> {
    let pointer = check("vkMapMemory", unsafe {
        context
            .device
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
    })?;
    for (offset, data) in writes {
        if data.is_empty() {
            continue;
        }
        let offset = usize::try_from(*offset).map_err(|_| Error::MemoryType)?;
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                pointer.cast::<u8>().add(offset),
                data.len(),
            );
        }
    }
    unsafe { context.device.unmap_memory(memory) };
    Ok(())
}

fn create_host_device_buffer(
    context: &crate::context::Context,
    data: &[u8],
    alignment: u64,
    extra_usage: vk::BufferUsageFlags,
) -> Result<(vk::Buffer, vk::DeviceMemory, vk::DeviceAddress), Error> {
    let alignment = alignment.max(1);
    let size = (data.len() as u64)
        .checked_add(alignment)
        .ok_or(Error::MemoryType)?;
    let create = vk::BufferCreateInfo::default()
        .size(size.max(1))
        .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | extra_usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = check("vkCreateBuffer", unsafe {
        context.device.create_buffer(&create, None)
    })?;
    let mut allocated = None;
    let result = (|| -> Result<(vk::DeviceMemory, vk::DeviceAddress), Error> {
        let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
        let memory_type = context
            .find_memory_type(
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(Error::MemoryType)?;
        let memory = context.allocate_memory(requirements.size.max(1), memory_type, None, true)?;
        allocated = Some(memory);
        check("vkBindBufferMemory", unsafe {
            context.device.bind_buffer_memory(buffer, memory, 0)
        })?;
        let info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let base = context.buffer_address(&info)?;
        let aligned = base
            .checked_add(alignment - 1)
            .map(|value| value / alignment * alignment)
            .ok_or(Error::MemoryType)?;
        let padding = aligned - base;
        let pointer = check("vkMapMemory", unsafe {
            context.device.map_memory(
                memory,
                0,
                requirements.size.max(1),
                vk::MemoryMapFlags::empty(),
            )
        })?;
        if !data.is_empty() {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    pointer.cast::<u8>().add(padding as usize),
                    data.len(),
                );
            }
        }
        unsafe { context.device.unmap_memory(memory) };
        Ok((memory, aligned))
    })();
    match result {
        Ok((memory, address)) => Ok((buffer, memory, address)),
        Err(error) => {
            unsafe {
                context.device.destroy_buffer(buffer, None);
                if let Some(memory) = allocated {
                    context.device.free_memory(memory, None);
                }
            }
            Err(error)
        }
    }
}

struct SuspendedInstance {
    begin: Box<Command>,
}

struct HostWriteStaging {
    realm: usize,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    placements: Vec<HostWritePlacement>,
}

struct HostWritePlacement {
    memory: ObjectId,
    memory_offset: u64,
    staged_offset: u64,
    size: u64,
}

const HOST_WRITE_ALIGNMENT: u64 = 4;

fn align_host_write(offset: u64) -> u64 {
    offset.div_ceil(HOST_WRITE_ALIGNMENT) * HOST_WRITE_ALIGNMENT
}

fn record_host_write_copies(
    device: &ash::Device,
    scene: &Scene,
    command_buffer: vk::CommandBuffer,
    staging: &HostWriteStaging,
    aliases: &mut Vec<(usize, vk::Buffer)>,
    realm: usize,
) -> Result<(), Error> {
    if staging.placements.is_empty() {
        return Ok(());
    }
    let mut memories: Vec<ObjectId> = staging
        .placements
        .iter()
        .map(|placement| placement.memory)
        .collect();
    memories.sort_unstable();
    memories.dedup();
    for memory in memories {
        let placements: Vec<&HostWritePlacement> = staging
            .placements
            .iter()
            .filter(|placement| placement.memory == memory)
            .collect();
        let cover_start = placements
            .iter()
            .map(|placement| placement.memory_offset)
            .min()
            .unwrap_or(0);
        let cover_end = placements
            .iter()
            .map(|placement| placement.memory_offset.saturating_add(placement.size))
            .max()
            .unwrap_or(0);
        if cover_end <= cover_start {
            continue;
        }
        let target = crate::content::memory_copy_target(
            scene,
            device,
            memory,
            cover_start,
            cover_end - cover_start,
            vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        if let Some(alias) = target.alias {
            aliases.push((realm, alias));
        }
        let base = cover_start - target.pad;
        let regions: Vec<vk::BufferCopy> = placements
            .iter()
            .map(|placement| {
                vk::BufferCopy::default()
                    .src_offset(placement.staged_offset)
                    .dst_offset(placement.memory_offset - base)
                    .size(placement.size)
            })
            .collect();
        unsafe {
            device.cmd_copy_buffer(command_buffer, staging.buffer, target.buffer, &regions);
        }
    }
    let barrier = vk::MemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
    unsafe {
        device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[barrier],
            &[],
            &[],
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct ProfileEvent {
    event: u32,
    kind: crate::frame::EventKind,
    views: u32,
}

#[derive(Clone, Copy, Debug)]
struct Remaining {
    commands: usize,
}

fn access3_pending(source_access_3: u64, destination_access_3: u64) -> Option<(u64, u64)> {
    (source_access_3 != 0 || destination_access_3 != 0)
        .then_some((source_access_3, destination_access_3))
}

fn attach_access3<T>(
    entries: &mut [T],
    pending: &[Option<(u64, u64)>],
    p_next: impl Fn(&mut T) -> &mut *const std::ffi::c_void,
) -> Vec<BarrierAccessFlags3> {
    let nodes: Vec<BarrierAccessFlags3> = pending
        .iter()
        .flatten()
        .map(
            |&(source_access_3, destination_access_3)| BarrierAccessFlags3 {
                s_type: STRUCTURE_TYPE_MEMORY_BARRIER_ACCESS_FLAGS_3,
                p_next: std::ptr::null(),
                source_access_3,
                destination_access_3,
            },
        )
        .collect();
    let mut index = 0usize;
    for (entry, pending) in entries.iter_mut().zip(pending) {
        if pending.is_some() {
            *p_next(entry) = std::ptr::from_ref(&nodes[index]).cast();
            index += 1;
        }
    }
    nodes
}

struct DependencyBarriers {
    memory: Vec<vk::MemoryBarrier2<'static>>,
    buffers: Vec<vk::BufferMemoryBarrier2<'static>>,
    images: Vec<vk::ImageMemoryBarrier2<'static>>,
    memory_access3: Vec<BarrierAccessFlags3>,
    buffer_access3: Vec<BarrierAccessFlags3>,
    image_access3: Vec<BarrierAccessFlags3>,
    tensor_barriers: Vec<godray_model::vulkan::tensor::TensorMemoryBarrierArm>,
    tensor_dependency: godray_model::vulkan::tensor::TensorDependencyInfoArm,
}

impl DependencyBarriers {
    fn info(&self, dependency_flags: u32) -> vk::DependencyInfo<'_> {
        let mut info = vk::DependencyInfo::default()
            .dependency_flags(vk::DependencyFlags::from_raw(dependency_flags))
            .memory_barriers(&self.memory)
            .buffer_memory_barriers(&self.buffers)
            .image_memory_barriers(&self.images);
        debug_assert_eq!(
            self.tensor_barriers.len(),
            self.tensor_dependency.tensor_memory_barrier_count as usize
        );
        if !self.tensor_barriers.is_empty() {
            info.p_next = std::ptr::from_ref(&self.tensor_dependency).cast();
        }
        info
    }

    fn legacy(&self, dependency_flags: u32) -> Result<Vec<LegacyBarriers<'_>>, Error> {
        if !self.tensor_barriers.is_empty() {
            return Err(Error::UnsupportedCapture(
                "a legacy pipeline barrier or event wait carries tensor barriers, which only synchronization2 can express".to_owned(),
            ));
        }
        if !self.memory_access3.is_empty()
            || !self.buffer_access3.is_empty()
            || !self.image_access3.is_empty()
        {
            return Err(Error::UnsupportedCapture(
                "a legacy pipeline barrier carries extended access flags, which only synchronization2 can express".to_owned(),
            ));
        }
        let pairs = |stage: vk::PipelineStageFlags2| -> Result<vk::PipelineStageFlags, Error> {
            let wide = stage.as_raw();
            if wide > u64::from(u32::MAX) {
                return Err(Error::UnsupportedCapture(
                    "the capture orders work with a synchronization2 stage mask beyond 32 bits, which the legacy pipeline barrier interface cannot express, so replaying it needs a device with synchronization2".to_owned(),
                ));
            }
            Ok(vk::PipelineStageFlags::from_raw(wide as u32))
        };
        let accesses = |access: vk::AccessFlags2| -> Result<vk::AccessFlags, Error> {
            let wide = access.as_raw();
            if wide > u64::from(u32::MAX) {
                return Err(Error::UnsupportedCapture(
                    "the capture orders work with a synchronization2 access mask beyond 32 bits, which the legacy pipeline barrier interface cannot express, so replaying it needs a device with synchronization2".to_owned(),
                ));
            }
            Ok(vk::AccessFlags::from_raw(wide as u32))
        };
        let memory: Vec<vk::MemoryBarrier<'_>> = self
            .memory
            .iter()
            .map(|barrier| {
                Ok(vk::MemoryBarrier::default()
                    .src_access_mask(accesses(barrier.src_access_mask)?)
                    .dst_access_mask(accesses(barrier.dst_access_mask)?))
            })
            .collect::<Result<_, Error>>()?;
        let buffers: Vec<vk::BufferMemoryBarrier<'_>> = self
            .buffers
            .iter()
            .map(|barrier| {
                Ok(vk::BufferMemoryBarrier::default()
                    .src_access_mask(accesses(barrier.src_access_mask)?)
                    .dst_access_mask(accesses(barrier.dst_access_mask)?)
                    .src_queue_family_index(barrier.src_queue_family_index)
                    .dst_queue_family_index(barrier.dst_queue_family_index)
                    .buffer(barrier.buffer)
                    .offset(barrier.offset)
                    .size(barrier.size))
            })
            .collect::<Result<_, Error>>()?;
        let images: Vec<vk::ImageMemoryBarrier<'_>> = self
            .images
            .iter()
            .map(|barrier| {
                Ok(vk::ImageMemoryBarrier::default()
                    .src_access_mask(accesses(barrier.src_access_mask)?)
                    .dst_access_mask(accesses(barrier.dst_access_mask)?)
                    .old_layout(barrier.old_layout)
                    .new_layout(barrier.new_layout)
                    .src_queue_family_index(barrier.src_queue_family_index)
                    .dst_queue_family_index(barrier.dst_queue_family_index)
                    .image(barrier.image)
                    .subresource_range(barrier.subresource_range))
            })
            .collect::<Result<_, Error>>()?;
        enum Owner {
            Memory(usize),
            Buffer(usize),
            Image(usize),
        }
        let mut owners: Vec<(Owner, vk::PipelineStageFlags, vk::PipelineStageFlags)> = Vec::new();
        for (index, barrier) in self.memory.iter().enumerate() {
            owners.push((
                Owner::Memory(index),
                pairs(barrier.src_stage_mask)?,
                pairs(barrier.dst_stage_mask)?,
            ));
        }
        for (index, barrier) in self.buffers.iter().enumerate() {
            owners.push((
                Owner::Buffer(index),
                pairs(barrier.src_stage_mask)?,
                pairs(barrier.dst_stage_mask)?,
            ));
        }
        for (index, barrier) in self.images.iter().enumerate() {
            owners.push((
                Owner::Image(index),
                pairs(barrier.src_stage_mask)?,
                pairs(barrier.dst_stage_mask)?,
            ));
        }
        let mut groups: Vec<LegacyBarriers<'_>> = Vec::new();
        let mut emitted: Vec<bool> = vec![false; owners.len()];
        for start in 0..owners.len() {
            if emitted[start] {
                continue;
            }
            let (_, source, destination) = owners[start];
            let mut group = LegacyBarriers {
                source,
                destination,
                flags: vk::DependencyFlags::from_raw(dependency_flags),
                memory: Vec::new(),
                buffers: Vec::new(),
                images: Vec::new(),
            };
            for (member, (owner, member_source, member_destination)) in owners.iter().enumerate() {
                if emitted[member] || (*member_source, *member_destination) != (source, destination)
                {
                    continue;
                }
                emitted[member] = true;
                match owner {
                    Owner::Memory(index) => group.memory.push(memory[*index]),
                    Owner::Buffer(index) => group.buffers.push(buffers[*index]),
                    Owner::Image(index) => group.images.push(images[*index]),
                }
            }
            groups.push(group);
        }
        Ok(groups)
    }
}

struct LegacyBarriers<'a> {
    source: vk::PipelineStageFlags,
    destination: vk::PipelineStageFlags,
    flags: vk::DependencyFlags,
    memory: Vec<vk::MemoryBarrier<'a>>,
    buffers: Vec<vk::BufferMemoryBarrier<'a>>,
    images: Vec<vk::ImageMemoryBarrier<'a>>,
}

#[derive(Clone)]
enum PassState {
    RenderPass {
        render_pass: vk::RenderPass,
        framebuffer: vk::Framebuffer,
        subpass: u32,
        render_pass_id: ObjectId,
        views: Vec<ObjectId>,
        profile: Option<crate::profile::Mark>,
    },
    DynamicRendering {
        flags: vk::RenderingFlags,
        view_mask: u32,
        colors: Vec<vk::Format>,
        depth: vk::Format,
        stencil: vk::Format,
        samples: vk::SampleCountFlags,
        begin: Box<Command>,
        profile: Option<crate::profile::Mark>,
    },
}

impl PassState {
    fn profile(&self) -> Option<crate::profile::Mark> {
        match self {
            Self::RenderPass { profile, .. } | Self::DynamicRendering { profile, .. } => *profile,
        }
    }

    fn profile_mut(&mut self) -> &mut Option<crate::profile::Mark> {
        match self {
            Self::RenderPass { profile, .. } | Self::DynamicRendering { profile, .. } => profile,
        }
    }
}

impl Replayer {
    fn record_primary(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        recording: u32,
        family: u32,
    ) -> Result<(), Error> {
        let info = capture
            .recordings
            .get(&recording)
            .cloned()
            .ok_or(Error::MissingObject(recording))?;
        if info.level != vk::CommandBufferLevel::PRIMARY.as_raw() as u32 {
            return Err(Error::UnsupportedCommand(
                "primary submission of a secondary",
            ));
        }
        let begin = capture.recording_begin(recording).unwrap_or_default();
        let mut begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::from_raw(begin.usage));
        let mut device_group = begin
            .device_mask
            .map(|mask| vk::DeviceGroupCommandBufferBeginInfo::default().device_mask(mask));
        if let Some(group) = device_group.as_mut() {
            begin_info = begin_info.push_next(group);
        }
        if self.suspended.is_none() {
            self.active_attachments.clear();
        }
        self.scratch_mark = self.scene.scratch_mark(self.recording_realm);
        check("vkBeginCommandBuffer", unsafe {
            self.realm()
                .device
                .begin_command_buffer(buffer, &begin_info)
        })?;
        let mut visited = BTreeSet::new();
        let mut passes = Vec::new();
        self.record_recording(
            capture,
            buffer,
            recording,
            &mut visited,
            &mut passes,
            family,
        )?;
        check("vkEndCommandBuffer", unsafe {
            self.realm().device.end_command_buffer(buffer)
        })
    }

    fn record_recording(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        recording: u32,
        visited: &mut BTreeSet<u32>,
        passes: &mut Vec<PassState>,
        family: u32,
    ) -> Result<(), Error> {
        if !visited.insert(recording) {
            self.warnings.push(format!(
                "recording {recording} executes itself recursively and was inlined once"
            ));
            return Ok(());
        }
        let query_mark = self.open_queries.len();
        let pass_mark = passes.len();
        let mut commands = capture.command_stream(recording)?;
        let mut cut = false;
        let mut position = 0u32;
        while let Some(command) = commands.next_command() {
            if self
                .remaining
                .is_some_and(|remaining| remaining.commands == 0)
            {
                cut = true;
                break;
            }
            let command = command?;
            if let Command::BeginRendering { flags, .. } = command.as_ref()
                && !vk::RenderingFlags::from_raw(*flags).contains(vk::RenderingFlags::RESUMING)
            {
                self.prepare_dynamic_rendering_layouts(
                    capture,
                    buffer,
                    recording,
                    position,
                    command.as_ref(),
                )?;
            }
            position = position.saturating_add(1);
            let ordinal = self.ordinal;
            self.ordinal = self.ordinal.saturating_add(1);
            let inside_pass = !passes.is_empty();
            self.record_edits(buffer, ordinal, inside_pass)?;
            let opened = self.open_profile(buffer, ordinal, family)?;
            self.record_command(
                capture, buffer, recording, &command, visited, passes, family, ordinal,
            )?;
            match opened {
                Some((mark, true)) => {
                    if let Some(state) = passes.last_mut() {
                        *state.profile_mut() = Some(mark);
                    }
                }
                Some((mark, false)) => self.end_profile(buffer, Some(mark)),
                None => {}
            }
            if let Some(remaining) = self.remaining.as_mut()
                && remaining.commands > 0
            {
                remaining.commands -= 1;
            }
        }
        if cut
            || self
                .remaining
                .is_some_and(|remaining| remaining.commands == 0)
        {
            if cut {
                self.truncated = true;
            }
            self.close_passes(capture, &buffer, passes, pass_mark, query_mark)?;
        }
        visited.remove(&recording);
        Ok(())
    }

    fn close_passes(
        &mut self,
        capture: &Capture,
        buffer: &vk::CommandBuffer,
        passes: &mut Vec<PassState>,
        pass_mark: usize,
        query_mark: usize,
    ) -> Result<(), Error> {
        loop {
            if self.open_queries.len() <= query_mark {
                break;
            }
            let Some((entry_buffer, _, _)) = self.open_queries.last() else {
                break;
            };
            if *entry_buffer != *buffer {
                self.warnings.push(
                    "the capture was cut while a query begun in another command buffer was still active, so replay left that query open and the buffer it belongs to cannot end validly"
                        .to_owned(),
                );
                break;
            }
            let Some((_, pool, query)) = self.open_queries.pop() else {
                break;
            };
            unsafe { self.realm().device.cmd_end_query(*buffer, pool, query) };
        }
        if passes.len() > pass_mark && self.suspended.is_some() {
            return Err(Error::SuspendedBoundary);
        }
        while passes.len() > pass_mark {
            let Some(state) = passes.pop() else {
                break;
            };
            let mark = state.profile();
            match state {
                PassState::RenderPass {
                    render_pass_id,
                    views,
                    subpass,
                    ..
                } => {
                    if let Some(render_pass) = capture.render_pass(render_pass_id) {
                        for next in (subpass + 1)..render_pass.subpasses.len() as u32 {
                            unsafe {
                                self.realm()
                                    .device
                                    .cmd_next_subpass(*buffer, vk::SubpassContents::INLINE)
                            };
                            self.enter_subpass_layouts(capture, render_pass_id, &views, next);
                        }
                    }
                    unsafe { self.realm().device.cmd_end_render_pass(*buffer) };
                    self.finish_render_pass_layouts(capture, render_pass_id, &views)?;
                }
                PassState::DynamicRendering { flags, .. } => {
                    if flags.contains(vk::RenderingFlags::SUSPENDING) {
                        return Err(Error::SuspendedBoundary);
                    }
                    unsafe { self.realm().device.cmd_end_rendering(*buffer) };
                }
            }
            self.end_profile(*buffer, mark);
        }
        Ok(())
    }

    fn end_profile(&self, buffer: vk::CommandBuffer, mark: Option<crate::profile::Mark>) {
        let Some((profiler, mark)) = self.profilers[self.recording_realm].as_ref().zip(mark) else {
            return;
        };
        profiler.end(&self.realm().device, buffer, mark);
    }

    fn open_profile(
        &mut self,
        buffer: vk::CommandBuffer,
        ordinal: u32,
        family: u32,
    ) -> Result<Option<(crate::profile::Mark, bool)>, Error> {
        if self.profilers[self.recording_realm].is_none() {
            return Ok(None);
        }
        let Some(event) = self.profile_events.get(&ordinal).copied() else {
            return Ok(None);
        };
        let bits = self
            .realm()
            .timestamp_valid_bits
            .get(&family)
            .copied()
            .unwrap_or(0);
        if bits == 0 {
            return Err(Error::ProfileUnsupported(format!(
                "queue family {family} reports no timestamp bits"
            )));
        }
        let pass = event.kind == crate::frame::EventKind::Pass;
        let count = if pass { 1 } else { event.views };
        let flags = self
            .realm()
            .queue_family_flags
            .get(&family)
            .copied()
            .unwrap_or_default();
        let profiler = self.profilers[self.recording_realm]
            .as_mut()
            .expect("godray profile is present when its events are indexed");
        let device = self.federation.realm(self.recording_realm).device.clone();
        let kind = match event.kind {
            crate::frame::EventKind::Draw => Some(godray_model::profile::ProfileKind::Draw),
            crate::frame::EventKind::Dispatch => Some(godray_model::profile::ProfileKind::Dispatch),
            _ => None,
        };
        let mark = profiler.take(&device, event.event, count, kind, family, flags)?;
        profiler.begin(&device, buffer, mark);
        Ok(Some((mark, pass)))
    }

    fn record_secondary(
        &mut self,
        capture: &Capture,
        recording: u32,
        visited: &mut BTreeSet<u32>,
        passes: &[PassState],
        family: u32,
    ) -> Result<vk::CommandBuffer, Error> {
        self.secondary.record(recording);
        let generation = self.scene.scratch_generation();
        if generation != self.secondary_generation {
            self.secondary_cache.clear();
            self.secondary_generation = generation;
        }
        let begin = capture.recording_begin(recording);
        let recorded = begin.as_ref().and_then(|begin| begin.inheritance.clone());
        let recorded_device_mask = begin.as_ref().and_then(|begin| begin.device_mask);
        let recorded_custom_resolve = recorded
            .as_ref()
            .and_then(|recorded| recorded.custom_resolve.clone());
        let recorded_attachment_location = recorded
            .as_ref()
            .and_then(|recorded| recorded.attachment_location.clone());
        let recorded_input_attachment_index = recorded
            .as_ref()
            .and_then(|recorded| recorded.input_attachment_index.clone());
        let usage = begin.as_ref().map(|begin| begin.usage).unwrap_or(0);
        let key = recorded
            .as_ref()
            .filter(|_| {
                self.profilers.iter().all(|profiler| profiler.is_none())
                    && self.variant.is_none()
                    && self.remaining.is_none()
                    && !self.edits_active
            })
            .map(|_| SecondaryKey {
                recording,
                realm: self.recording_realm,
                family,
                descriptor_sequence: self.descriptor_sequence,
            });
        if let Some(key) = key
            && let Some(buffer) = self.secondary_cache.get(&key).copied()
        {
            self.secondary.record_reuse();
            return Ok(buffer);
        }
        let outer_mark = self.scratch_mark;
        let pool = self.realm().pool(family)?;
        let allocate = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::SECONDARY)
            .command_buffer_count(1);
        let buffers = check("vkAllocateCommandBuffers", unsafe {
            self.realm().device.allocate_command_buffers(&allocate)
        })?;
        let buffer = buffers[0];
        self.secondaries
            .push((family, self.recording_realm, buffer));
        self.command_buffer_count += 1;
        let mut colors = Vec::new();
        let mut rendering = vk::CommandBufferInheritanceRenderingInfo::default();
        let mut inheritance = vk::CommandBufferInheritanceInfo::default();
        let mut flags = vk::CommandBufferUsageFlags::from_raw(usage)
            & vk::CommandBufferUsageFlags::SIMULTANEOUS_USE;
        let mut tile_shading = None;
        match recorded {
            Some(recorded) => {
                tile_shading = recorded.tile_shading;
                if recorded.render_pass.raw() != 0 {
                    let render_pass = self
                        .scene
                        .render_passes
                        .get(&recorded.render_pass)
                        .copied()
                        .ok_or(Error::MissingObject(recorded.render_pass.raw()))?;
                    inheritance = inheritance
                        .render_pass(render_pass)
                        .subpass(recorded.subpass);
                    if recorded.framebuffer.raw() != 0 {
                        let framebuffer = self
                            .scene
                            .framebuffers
                            .get(&recorded.framebuffer)
                            .copied()
                            .ok_or(Error::MissingObject(recorded.framebuffer.raw()))?;
                        inheritance = inheritance.framebuffer(framebuffer);
                    }
                    flags |= vk::CommandBufferUsageFlags::RENDER_PASS_CONTINUE;
                } else if let Some(recorded) = &recorded.rendering {
                    colors.extend(
                        recorded
                            .color_formats
                            .iter()
                            .map(|format| vk::Format::from_raw(*format as i32)),
                    );
                    rendering = rendering
                        .flags(
                            vk::RenderingFlags::from_raw(recorded.flags)
                                & !(vk::RenderingFlags::SUSPENDING
                                    | vk::RenderingFlags::RESUMING
                                    | vk::RenderingFlags::CONTENTS_SECONDARY_COMMAND_BUFFERS),
                        )
                        .view_mask(recorded.view_mask)
                        .color_attachment_formats(&colors)
                        .depth_attachment_format(vk::Format::from_raw(recorded.depth_format as i32))
                        .stencil_attachment_format(vk::Format::from_raw(
                            recorded.stencil_format as i32,
                        ))
                        .rasterization_samples(vk::SampleCountFlags::from_raw(
                            recorded.rasterization_samples,
                        ));
                    inheritance = inheritance.push_next(&mut rendering);
                    flags |= vk::CommandBufferUsageFlags::RENDER_PASS_CONTINUE;
                }
                inheritance = inheritance
                    .occlusion_query_enable(recorded.occlusion_query)
                    .query_flags(vk::QueryControlFlags::from_raw(recorded.query_flags))
                    .pipeline_statistics(vk::QueryPipelineStatisticFlags::from_raw(
                        recorded.pipeline_statistics,
                    ));
            }
            None => {
                match passes.last().cloned() {
                    Some(PassState::RenderPass {
                        render_pass,
                        framebuffer,
                        subpass,
                        render_pass_id,
                        ..
                    }) => {
                        tile_shading = capture.objects.get(render_pass_id).and_then(|entry| {
                            match &entry.object {
                                Object::RenderPass(pass) => pass.tile_shading,
                                _ => None,
                            }
                        });
                        inheritance = inheritance
                            .render_pass(render_pass)
                            .subpass(subpass)
                            .framebuffer(framebuffer);
                        flags |= vk::CommandBufferUsageFlags::RENDER_PASS_CONTINUE;
                    }
                    Some(PassState::DynamicRendering {
                        flags: rendering_flags,
                        view_mask,
                        colors: formats,
                        depth,
                        stencil,
                        samples,
                        begin,
                        ..
                    }) => {
                        if let Command::BeginRendering {
                            tile_shading: Some(tile),
                            ..
                        } = begin.as_ref()
                        {
                            tile_shading = Some(*tile);
                        }
                        colors.extend(formats);
                        rendering = rendering
                            .flags(
                                rendering_flags
                                    & !(vk::RenderingFlags::SUSPENDING
                                        | vk::RenderingFlags::RESUMING
                                        | vk::RenderingFlags::CONTENTS_SECONDARY_COMMAND_BUFFERS),
                            )
                            .view_mask(view_mask)
                            .color_attachment_formats(&colors)
                            .depth_attachment_format(depth)
                            .stencil_attachment_format(stencil)
                            .rasterization_samples(samples);
                        inheritance = inheritance.push_next(&mut rendering);
                        flags |= vk::CommandBufferUsageFlags::RENDER_PASS_CONTINUE;
                    }
                    None => {}
                }
            }
        }
        let custom_resolve_formats: Vec<vk::Format> = recorded_custom_resolve
            .as_ref()
            .map(|resolve| {
                resolve
                    .color_formats
                    .iter()
                    .map(|format| vk::Format::from_raw(*format as i32))
                    .collect()
            })
            .unwrap_or_default();
        let mut custom_resolve_info =
            recorded_custom_resolve.map(|resolve| crate::address::CustomResolveCreateInfoExt {
                s_type: crate::address::STRUCTURE_TYPE_CUSTOM_RESOLVE_CREATE_INFO_EXT,
                p_next: inheritance.p_next,
                custom_resolve: u32::from(resolve.enabled),
                color_attachment_count: resolve.color_formats.len() as u32,
                p_color_attachment_formats: custom_resolve_formats.as_ptr(),
                depth_attachment_format: vk::Format::from_raw(resolve.depth_format as i32),
                stencil_attachment_format: vk::Format::from_raw(resolve.stencil_format as i32),
            });
        if let Some(resolve) = custom_resolve_info.as_mut() {
            resolve.p_next = inheritance.p_next;
            inheritance.p_next =
                (resolve as *const crate::address::CustomResolveCreateInfoExt).cast();
        }
        let mut tile_info =
            tile_shading.map(|tile| crate::address::RenderPassTileShadingCreateInfoQcom {
                s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_TILE_SHADING_CREATE_INFO_QCOM,
                p_next: std::ptr::null(),
                flags: tile.flags,
                apron: vk::Extent2D {
                    width: tile.apron[0],
                    height: tile.apron[1],
                },
            });
        if let Some(tile) = tile_info.as_mut() {
            tile.p_next = inheritance.p_next;
            inheritance.p_next =
                (tile as *const crate::address::RenderPassTileShadingCreateInfoQcom).cast();
        }
        let attachment_location_values: Vec<u32> = recorded_attachment_location
            .as_ref()
            .map(|location| location.color_attachment_locations.clone())
            .unwrap_or_default();
        let mut attachment_location_info = recorded_attachment_location.as_ref().map(|location| {
            vk::RenderingAttachmentLocationInfoKHR {
                color_attachment_count: location.color_attachment_count,
                p_color_attachment_locations: if attachment_location_values.is_empty() {
                    std::ptr::null()
                } else {
                    attachment_location_values.as_ptr()
                },
                ..Default::default()
            }
        });
        if let Some(location) = attachment_location_info.as_mut() {
            inheritance = inheritance.push_next(location);
        }
        let input_attachment_colors: Vec<u32> = recorded_input_attachment_index
            .as_ref()
            .map(|index| index.color_attachment_input_indices.clone())
            .unwrap_or_default();
        let input_attachment_depth = recorded_input_attachment_index
            .as_ref()
            .and_then(|index| index.depth_input_attachment_index);
        let input_attachment_stencil = recorded_input_attachment_index
            .as_ref()
            .and_then(|index| index.stencil_input_attachment_index);
        let mut input_attachment_index_info =
            recorded_input_attachment_index.as_ref().map(|index| {
                vk::RenderingInputAttachmentIndexInfoKHR {
                    color_attachment_count: index.color_attachment_count,
                    p_color_attachment_input_indices: if input_attachment_colors.is_empty() {
                        std::ptr::null()
                    } else {
                        input_attachment_colors.as_ptr()
                    },
                    p_depth_input_attachment_index: input_attachment_depth
                        .as_ref()
                        .map_or(std::ptr::null(), |value| value as *const u32),
                    p_stencil_input_attachment_index: input_attachment_stencil
                        .as_ref()
                        .map_or(std::ptr::null(), |value| value as *const u32),
                    ..Default::default()
                }
            });
        if let Some(index) = input_attachment_index_info.as_mut() {
            inheritance = inheritance.push_next(index);
        }
        let mut begin = vk::CommandBufferBeginInfo::default()
            .flags(flags)
            .inheritance_info(&inheritance);
        let mut device_group = recorded_device_mask
            .map(|mask| vk::DeviceGroupCommandBufferBeginInfo::default().device_mask(mask));
        if let Some(group) = device_group.as_mut() {
            begin = begin.push_next(group);
        }
        self.scratch_mark = self.scene.scratch_mark(self.recording_realm);
        check("vkBeginCommandBuffer", unsafe {
            self.realm().device.begin_command_buffer(buffer, &begin)
        })?;
        let mut child_passes = passes.to_vec();
        self.record_recording(
            capture,
            buffer,
            recording,
            visited,
            &mut child_passes,
            family,
        )?;
        check("vkEndCommandBuffer", unsafe {
            self.realm().device.end_command_buffer(buffer)
        })?;
        self.scratch_mark = outer_mark;
        let current = self.scene.scratch_generation();
        if current == self.secondary_generation {
            if let Some(key) = key {
                self.secondary_cache.insert(key, buffer);
            }
        } else {
            self.secondary_cache.clear();
            self.secondary_generation = current;
        }
        Ok(buffer)
    }

    fn apply_variant(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        ordinal: u32,
    ) -> Result<(), Error> {
        let Some(variant) = self.variant else {
            return Ok(());
        };
        if ordinal == variant.start
            && let Some(pipeline) = self
                .bound_pipelines
                .get(&(buffer, vk::PipelineBindPoint::GRAPHICS.as_raw() as u32))
                .copied()
        {
            if let Some(handle) = self.scene.create_graphics_pipeline_variant(
                self.federation.realm(self.recording_realm),
                capture,
                pipeline,
                variant.kind,
            )? {
                unsafe {
                    self.realm().device.cmd_bind_pipeline(
                        buffer,
                        vk::PipelineBindPoint::GRAPHICS,
                        handle,
                    )
                };
                self.apply_bound_pipeline_state_override(buffer, vk::PipelineBindPoint::GRAPHICS)?;
                self.variant = Some(VariantWindow {
                    bound: Some(pipeline),
                    ..variant
                });
            }
            return Ok(());
        }
        if ordinal == variant.end
            && let Some(pipeline) = variant.bound
        {
            let handle = self
                .scene
                .graphics_pipelines
                .get(&pipeline)
                .copied()
                .ok_or(Error::MissingObject(pipeline.raw()))?;
            unsafe {
                self.realm().device.cmd_bind_pipeline(
                    buffer,
                    vk::PipelineBindPoint::GRAPHICS,
                    handle,
                )
            };
            self.apply_bound_pipeline_state_override(buffer, vk::PipelineBindPoint::GRAPHICS)?;
            self.variant = Some(VariantWindow {
                bound: None,
                ..variant
            });
        }
        Ok(())
    }

    fn variant_pipeline_in_window(
        &mut self,
        capture: &Capture,
        pipeline: ObjectId,
        ordinal: u32,
    ) -> Result<Option<vk::Pipeline>, Error> {
        let Some(variant) = self.variant else {
            return Ok(None);
        };
        if ordinal < variant.start || ordinal >= variant.end {
            return Ok(None);
        }
        let Some(handle) = self.scene.create_graphics_pipeline_variant(
            self.federation.realm(self.recording_realm),
            capture,
            pipeline,
            variant.kind,
        )?
        else {
            return Ok(None);
        };
        self.variant = Some(VariantWindow {
            bound: Some(pipeline),
            ..variant
        });
        Ok(Some(handle))
    }

    fn shader_pipeline_handle(&self, id: ObjectId, bind_point: u32) -> Result<vk::Pipeline, Error> {
        match bind_point {
            raw if raw == vk::PipelineBindPoint::GRAPHICS.as_raw() as u32 => self
                .scene
                .graphics_pipelines
                .get(&id)
                .copied()
                .ok_or(Error::MissingObject(id.raw())),
            raw if raw == vk::PipelineBindPoint::COMPUTE.as_raw() as u32 => self
                .scene
                .compute_pipelines
                .get(&id)
                .copied()
                .ok_or(Error::MissingObject(id.raw())),
            raw if raw == RAY_TRACING_BIND_POINT => self
                .scene
                .ray_tracing_pipelines
                .get(&id)
                .copied()
                .ok_or(Error::MissingObject(id.raw())),
            _ => Err(Error::UnsupportedCommand("shader trace bind point")),
        }
    }

    fn push_shader_constant(
        &self,
        buffer: vk::CommandBuffer,
        push: &crate::instrument::ShaderProbePushConstant,
    ) -> Result<(), Error> {
        let layout = *self
            .scene
            .pipeline_layouts
            .get(&push.layout)
            .ok_or(Error::MissingObject(push.layout.raw()))?;
        let data = push.value.to_le_bytes();
        unsafe {
            self.realm().device.cmd_push_constants(
                buffer,
                layout,
                vk::ShaderStageFlags::FRAGMENT,
                push.offset,
                &data,
            )
        };
        Ok(())
    }

    fn enter_shader_window(
        &mut self,
        buffer: vk::CommandBuffer,
        binding: &crate::instrument::ShaderProbeBinding,
        push_constant: Option<crate::instrument::ShaderProbePushConstant>,
    ) -> Result<bool, Error> {
        match binding {
            crate::instrument::ShaderProbeBinding::Pipeline {
                original,
                alternate,
                bind_point,
            } => {
                if self.bound_pipelines.get(&(buffer, *bind_point)).copied() != Some(*original) {
                    return Ok(false);
                }
                let handle = self.shader_pipeline_handle(*alternate, *bind_point)?;
                unsafe {
                    self.realm().device.cmd_bind_pipeline(
                        buffer,
                        vk::PipelineBindPoint::from_raw(*bind_point as i32),
                        handle,
                    )
                };
                self.apply_bound_pipeline_state_override(
                    buffer,
                    vk::PipelineBindPoint::from_raw(*bind_point as i32),
                )?;
                if let Some(push) = push_constant {
                    self.push_shader_constant(buffer, &push)?;
                }
                Ok(true)
            }
            crate::instrument::ShaderProbeBinding::ShaderObjects(bindings) => {
                if bindings.is_empty() {
                    return Ok(false);
                }
                let bind = self
                    .realm()
                    .optional
                    .bind_shaders
                    .ok_or(Error::UnsupportedCommand("shader object binding"))?;
                let stages: Vec<vk::ShaderStageFlags> = bindings
                    .iter()
                    .map(|binding| vk::ShaderStageFlags::from_raw(binding.stage))
                    .collect();
                let shaders: Vec<vk::ShaderEXT> = bindings
                    .iter()
                    .map(|binding| {
                        self.scene
                            .shader_objects
                            .get(&binding.alternate)
                            .copied()
                            .ok_or(Error::MissingObject(binding.alternate.raw()))
                    })
                    .collect::<Result<_, _>>()?;
                unsafe {
                    bind(
                        buffer,
                        stages.len() as u32,
                        stages.as_ptr(),
                        shaders.as_ptr(),
                    )
                };
                Ok(true)
            }
        }
    }

    fn restore_shader_window(
        &mut self,
        buffer: vk::CommandBuffer,
        binding: &crate::instrument::ShaderProbeBinding,
    ) -> Result<(), Error> {
        match binding {
            crate::instrument::ShaderProbeBinding::Pipeline {
                original,
                bind_point,
                ..
            } => {
                if self.bound_pipelines.get(&(buffer, *bind_point)).copied() != Some(*original) {
                    return Ok(());
                }
                let handle = self.shader_pipeline_handle(*original, *bind_point)?;
                unsafe {
                    self.realm().device.cmd_bind_pipeline(
                        buffer,
                        vk::PipelineBindPoint::from_raw(*bind_point as i32),
                        handle,
                    )
                };
                self.apply_bound_pipeline_state_override(
                    buffer,
                    vk::PipelineBindPoint::from_raw(*bind_point as i32),
                )?;
            }
            crate::instrument::ShaderProbeBinding::ShaderObjects(bindings) => {
                if bindings.is_empty() {
                    return Ok(());
                }
                let bind = self
                    .realm()
                    .optional
                    .bind_shaders
                    .ok_or(Error::UnsupportedCommand("shader object binding"))?;
                let stages: Vec<vk::ShaderStageFlags> = bindings
                    .iter()
                    .map(|binding| vk::ShaderStageFlags::from_raw(binding.stage))
                    .collect();
                let shaders: Vec<vk::ShaderEXT> = bindings
                    .iter()
                    .map(|binding| {
                        self.scene
                            .shader_objects
                            .get(&binding.original)
                            .copied()
                            .ok_or(Error::MissingObject(binding.original.raw()))
                    })
                    .collect::<Result<_, _>>()?;
                unsafe {
                    bind(
                        buffer,
                        stages.len() as u32,
                        stages.as_ptr(),
                        shaders.as_ptr(),
                    )
                };
            }
        }
        Ok(())
    }

    fn apply_shader_windows(
        &mut self,
        buffer: vk::CommandBuffer,
        ordinal: u32,
    ) -> Result<(), Error> {
        while let Some(index) = self
            .shader_windows
            .iter()
            .position(|window| window.active && ordinal >= window.end)
        {
            let binding = self.shader_windows[index].binding.clone();
            self.shader_windows[index].active = false;
            self.restore_shader_window(buffer, &binding)?;
        }
        while let Some(index) = self
            .shader_windows
            .iter()
            .position(|window| !window.active && ordinal == window.start)
        {
            let binding = self.shader_windows[index].binding.clone();
            let push_constant = self.shader_windows[index].push_constant;
            if !self.enter_shader_window(buffer, &binding, push_constant)? {
                break;
            }
            self.shader_windows[index].active = true;
        }
        Ok(())
    }

    fn record_command(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        recording: u32,
        command: &Command,
        visited: &mut BTreeSet<u32>,
        passes: &mut Vec<PassState>,
        family: u32,
        ordinal: u32,
    ) -> Result<(), Error> {
        self.apply_variant(capture, buffer, ordinal)?;
        self.apply_shader_windows(buffer, ordinal)?;
        if self.suspended.is_some()
            && !matches!(
                command,
                Command::BeginRendering { flags, .. }
                    if vk::RenderingFlags::from_raw(*flags).contains(vk::RenderingFlags::RESUMING)
            )
        {
            return Err(Error::SuspendedSequence);
        }
        match command {
            Command::BeginRenderPass { .. } => {
                self.begin_render_pass(capture, buffer, command, passes)?;
            }
            Command::NextSubpass {
                subpass_contents,
                fragment_density_offsets,
            } => {
                let contents = vk::SubpassContents::from_raw(*subpass_contents as i32);
                if fragment_density_offsets.is_empty() {
                    unsafe { self.realm().device.cmd_next_subpass(buffer, contents) };
                } else {
                    let Some(call) = self.realm().optional.cmd_next_subpass2 else {
                        return Err(Error::MissingExtension("VK_KHR_create_renderpass2"));
                    };
                    let values = offset_values(fragment_density_offsets);
                    let end_info = crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt {
                        s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_FRAGMENT_DENSITY_MAP_OFFSET_END_INFO_EXT,
                        p_next: std::ptr::null(),
                        fragment_density_offset_count: values.len() as u32,
                        p_fragment_density_offsets: values.as_ptr(),
                    };
                    let subpass_end = vk::SubpassEndInfo {
                        p_next: (&end_info
                            as *const crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt)
                            .cast(),
                        ..Default::default()
                    };
                    let subpass_begin = vk::SubpassBeginInfo::default().contents(contents);
                    unsafe { call(buffer, &subpass_begin, &subpass_end) };
                }
                if let Some(PassState::RenderPass {
                    subpass,
                    render_pass_id,
                    views,
                    ..
                }) = passes.last_mut()
                {
                    *subpass = subpass.saturating_add(1);
                    let current = *subpass;
                    let render_pass_id = *render_pass_id;
                    let views = views.clone();
                    self.enter_subpass_layouts(capture, render_pass_id, &views, current);
                }
            }
            Command::EndRenderPass {
                fragment_density_offsets,
            } => {
                if fragment_density_offsets.is_empty() {
                    unsafe { self.realm().device.cmd_end_render_pass(buffer) };
                } else {
                    let Some(call) = self.realm().optional.cmd_end_render_pass2 else {
                        return Err(Error::MissingExtension("VK_KHR_create_renderpass2"));
                    };
                    let values = offset_values(fragment_density_offsets);
                    let end_info = crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt {
                        s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_FRAGMENT_DENSITY_MAP_OFFSET_END_INFO_EXT,
                        p_next: std::ptr::null(),
                        fragment_density_offset_count: values.len() as u32,
                        p_fragment_density_offsets: values.as_ptr(),
                    };
                    let subpass_end = vk::SubpassEndInfo {
                        p_next: (&end_info
                            as *const crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt)
                            .cast(),
                        ..Default::default()
                    };
                    unsafe { call(buffer, &subpass_end) };
                }
                self.active_attachments.clear();
                if let Some(state) = passes.pop() {
                    let mark = state.profile();
                    if let PassState::RenderPass {
                        render_pass_id,
                        views,
                        ..
                    } = state
                    {
                        self.finish_render_pass_layouts(capture, render_pass_id, &views)?;
                    }
                    self.end_profile(buffer, mark);
                }
            }
            Command::BeginRendering { flags, .. } => {
                let flags = vk::RenderingFlags::from_raw(*flags);
                if let Some(suspended) = self.suspended.take() {
                    if !same_rendering_instance(&suspended.begin, command) {
                        return Err(Error::RenderingMismatch);
                    }
                    self.begin_rendering(buffer, command, passes)?;
                } else if flags.contains(vk::RenderingFlags::RESUMING) {
                    return Err(Error::ResumeWithoutSuspension);
                } else {
                    if flags.contains(vk::RenderingFlags::SUSPENDING)
                        && self.profilers[self.recording_realm].is_some()
                    {
                        return Err(Error::ProfileUnsupported(
                            "the frame suspends a render pass instance, and profiling cannot place a timestamp between a suspended and a resumed instance"
                                .to_owned(),
                        ));
                    }
                    self.begin_rendering(buffer, command, passes)?;
                }
            }
            Command::EndRendering {
                fragment_density_offsets,
            } => {
                if fragment_density_offsets.is_empty() {
                    unsafe { self.realm().device.cmd_end_rendering(buffer) };
                } else {
                    let Some(call) = self.realm().optional.cmd_end_rendering2 else {
                        return Err(Error::MissingExtension(
                            "VK_EXT_fragment_density_map_offset",
                        ));
                    };
                    let values = offset_values(fragment_density_offsets);
                    let offsets = crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt {
                        s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_FRAGMENT_DENSITY_MAP_OFFSET_END_INFO_EXT,
                        p_next: std::ptr::null(),
                        fragment_density_offset_count: values.len() as u32,
                        p_fragment_density_offsets: values.as_ptr(),
                    };
                    let end_info = crate::address::RenderingEndInfoKhr {
                        s_type: crate::address::STRUCTURE_TYPE_RENDERING_END_INFO_KHR,
                        p_next: (&offsets
                            as *const crate::address::RenderPassFragmentDensityMapOffsetEndInfoExt)
                            .cast(),
                    };
                    unsafe { call(buffer, &end_info) };
                }
                let state = passes.pop();
                if let Some(state) = state {
                    self.end_profile(buffer, state.profile());
                    if let PassState::DynamicRendering { flags, begin, .. } = state
                        && flags.contains(vk::RenderingFlags::SUSPENDING)
                    {
                        self.suspended = Some(SuspendedInstance { begin });
                        return Ok(());
                    }
                }
                self.in_rendering = false;
                self.active_attachments.clear();
            }
            Command::BeginCustomResolve => {
                let Some(call) = self.realm().optional.cmd_begin_custom_resolve_ext else {
                    return Err(Error::MissingExtension("VK_EXT_custom_resolve"));
                };
                let info = crate::address::BeginCustomResolveInfoExt {
                    s_type: crate::address::STRUCTURE_TYPE_BEGIN_CUSTOM_RESOLVE_INFO_EXT,
                    p_next: std::ptr::null(),
                };
                unsafe { call(buffer, &info) };
            }
            Command::BindPipelineShaderGroup {
                bind_point,
                pipeline,
                group,
            } => {
                let Some(bind) = self.realm().optional.cmd_bind_pipeline_shader_group_nv else {
                    return Err(Error::MissingExtension("VK_NV_device_generated_commands"));
                };
                let handle = self.scene.pipeline(*pipeline)?;
                let bind_point = vk::PipelineBindPoint::from_raw(*bind_point as i32);
                unsafe {
                    self.realm()
                        .device
                        .cmd_bind_pipeline(buffer, bind_point, handle);
                    bind(buffer, bind_point, handle, *group);
                }
                self.apply_bound_pipeline_state_override(buffer, bind_point)?;
            }
            Command::BindPipeline {
                bind_point,
                pipeline,
            } => {
                let trace_handle = self.shader_windows.iter().enumerate().find_map(
                    |(index, window)| match &window.binding {
                        crate::instrument::ShaderProbeBinding::Pipeline {
                            original,
                            alternate,
                            bind_point: window_bind_point,
                        } if *original == *pipeline
                            && *window_bind_point == *bind_point
                            && ordinal >= window.start
                            && ordinal < window.end =>
                        {
                            Some((index, *alternate, window.push_constant))
                        }
                        _ => None,
                    },
                );
                let mut push_constant = None;
                let handle = if let Some((index, alternate, push)) = trace_handle {
                    push_constant = push;
                    self.shader_windows[index].active = true;
                    match *bind_point {
                        raw if raw == vk::PipelineBindPoint::GRAPHICS.as_raw() as u32 => *self
                            .scene
                            .graphics_pipelines
                            .get(&alternate)
                            .ok_or(Error::MissingObject(alternate.raw()))?,
                        raw if raw == vk::PipelineBindPoint::COMPUTE.as_raw() as u32 => *self
                            .scene
                            .compute_pipelines
                            .get(&alternate)
                            .ok_or(Error::MissingObject(alternate.raw()))?,
                        raw if raw == vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32 => {
                            *self
                                .scene
                                .ray_tracing_pipelines
                                .get(&alternate)
                                .ok_or(Error::MissingObject(alternate.raw()))?
                        }
                        _ => return Err(Error::UnsupportedCommand("shader trace bind point")),
                    }
                } else if *bind_point == vk::PipelineBindPoint::GRAPHICS.as_raw() as u32 {
                    match self.variant_pipeline_in_window(capture, *pipeline, ordinal)? {
                        Some(handle) => handle,
                        None => *self
                            .scene
                            .graphics_pipelines
                            .get(pipeline)
                            .ok_or(Error::MissingObject(pipeline.raw()))?,
                    }
                } else if *bind_point == vk::PipelineBindPoint::COMPUTE.as_raw() as u32 {
                    *self
                        .scene
                        .compute_pipelines
                        .get(pipeline)
                        .ok_or(Error::MissingObject(pipeline.raw()))?
                } else if *bind_point == vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32 {
                    *self
                        .scene
                        .ray_tracing_pipelines
                        .get(pipeline)
                        .ok_or(Error::MissingObject(pipeline.raw()))?
                } else if *bind_point
                    == vk::PipelineBindPoint::SUBPASS_SHADING_HUAWEI.as_raw() as u32
                {
                    *self
                        .scene
                        .compute_pipelines
                        .get(pipeline)
                        .ok_or(Error::MissingObject(pipeline.raw()))?
                } else if *bind_point
                    == godray_model::vulkan::execution_graph::PIPELINE_BIND_POINT_EXECUTION_GRAPH_AMDX
                {
                    *self
                        .scene
                        .execution_graph_pipelines
                        .get(pipeline)
                        .ok_or(Error::MissingObject(pipeline.raw()))?
                } else {
                    return Err(Error::UnsupportedCommand("pipeline bind point"));
                };
                let layout = self.pipeline_layout_of(capture, *pipeline)?;
                self.bound_layouts.insert(buffer, layout);
                self.bound_pipelines
                    .insert((buffer, *bind_point), *pipeline);
                unsafe {
                    self.realm().device.cmd_bind_pipeline(
                        buffer,
                        vk::PipelineBindPoint::from_raw(*bind_point as i32),
                        handle,
                    )
                };
                self.apply_bound_pipeline_state_override(
                    buffer,
                    vk::PipelineBindPoint::from_raw(*bind_point as i32),
                )?;
                if let Some(push) = push_constant {
                    self.push_shader_constant(buffer, &push)?;
                }
            }
            Command::BindDescriptorSets {
                bind_point,
                layout,
                first_set,
                sets,
                dynamic_offsets,
            } => {
                let layout = *self
                    .scene
                    .pipeline_layouts
                    .get(layout)
                    .ok_or(Error::MissingObject(layout.raw()))?;
                let handles: Vec<vk::DescriptorSet> = sets
                    .iter()
                    .map(|set| self.scene.descriptor_set(*set, self.descriptor_sequence))
                    .collect::<Result<_, _>>()?;
                self.ensure_descriptor_layouts(capture, buffer, sets)?;
                unsafe {
                    self.realm().device.cmd_bind_descriptor_sets(
                        buffer,
                        vk::PipelineBindPoint::from_raw(*bind_point as i32),
                        layout,
                        *first_set,
                        &handles,
                        dynamic_offsets,
                    )
                };
            }
            Command::SetDescriptorBufferOffsets {
                bind_point,
                layout,
                sets,
            } => {
                let layout = *self
                    .scene
                    .pipeline_layouts
                    .get(layout)
                    .ok_or(Error::MissingObject(layout.raw()))?;
                let point = vk::PipelineBindPoint::from_raw(*bind_point as i32);
                for set in sets {
                    let handle = self.scene.descriptor_buffer_set(
                        set.buffer,
                        set.offset,
                        set.layout,
                        self.descriptor_sequence,
                    )?;

                    if let Some(set_content) = capture.descriptor_buffer_bindings(
                        set.buffer,
                        set.offset,
                        set.layout,
                        self.descriptor_sequence,
                    ) {
                        self.ensure_binding_layouts(buffer, &set_content.bindings)?;
                    }
                    unsafe {
                        self.realm().device.cmd_bind_descriptor_sets(
                            buffer,
                            point,
                            layout,
                            set.set,
                            std::slice::from_ref(&handle),
                            &[],
                        )
                    };
                }
            }
            Command::BindDescriptorBufferEmbeddedSamplers {
                bind_point,
                layout,
                set,
            } => {
                let pipeline_layout = *self
                    .scene
                    .pipeline_layouts
                    .get(layout)
                    .ok_or(Error::MissingObject(layout.raw()))?;
                let Some(Object::PipelineLayout(description)) =
                    capture.objects.get(*layout).map(|entry| &entry.object)
                else {
                    return Err(Error::MissingObject(layout.raw()));
                };
                let set_layout = description.set_layouts.get(*set as usize).copied().ok_or(
                    Error::MissingPipelineLayoutSet {
                        layout: layout.raw(),
                        set: *set,
                    },
                )?;
                let handle = *self
                    .scene
                    .embedded_sampler_sets
                    .get(&set_layout)
                    .ok_or(Error::MissingObject(set_layout.raw()))?;
                let point = vk::PipelineBindPoint::from_raw(*bind_point as i32);
                unsafe {
                    self.realm().device.cmd_bind_descriptor_sets(
                        buffer,
                        point,
                        pipeline_layout,
                        *set,
                        std::slice::from_ref(&handle),
                        &[],
                    )
                };
            }
            Command::BindDescriptorBuffers { .. } => {}
            Command::BindResourceHeap {
                buffer: heap,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => {
                let bind = self
                    .realm()
                    .optional
                    .cmd_bind_resource_heap
                    .ok_or(Error::UnsupportedCommand("descriptor heap binding"))?;
                let address = self.scene.buffer_address(*heap)? + offset;
                let info = BindHeapInfo {
                    s_type: 1_000_135_003,
                    p_next: std::ptr::null(),
                    heap_range: DeviceAddressRange {
                        address,
                        size: *size,
                    },
                    reserved_range_offset: *reserved_offset,
                    reserved_range_size: *reserved_size,
                };
                unsafe { bind(buffer, &info) };
            }
            Command::BindSamplerHeap {
                buffer: heap,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => {
                let bind = self
                    .realm()
                    .optional
                    .cmd_bind_sampler_heap
                    .ok_or(Error::UnsupportedCommand("descriptor sampler heap binding"))?;
                let address = self.scene.buffer_address(*heap)? + offset;
                let info = BindHeapInfo {
                    s_type: 1_000_135_003,
                    p_next: std::ptr::null(),
                    heap_range: DeviceAddressRange {
                        address,
                        size: *size,
                    },
                    reserved_range_offset: *reserved_offset,
                    reserved_range_size: *reserved_size,
                };
                unsafe { bind(buffer, &info) };
            }
            Command::PushData { offset, bank, data } => {
                let push = self
                    .realm()
                    .optional
                    .cmd_push_data
                    .ok_or(Error::UnsupportedCommand("descriptor heap push data"))?;
                let mut patched = data.clone();
                self.patcher.relocate_addresses(
                    &mut patched,
                    *offset as usize,
                    self.recording_realm,
                )?;
                let bank_info = godray_model::vulkan::push_bank::PushConstantBankInfoNv {
                    s_type:
                        godray_model::vulkan::push_bank::STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
                    p_next: std::ptr::null(),
                    bank: *bank,
                };
                let info = PushDataInfo {
                    s_type: 1_000_135_004,
                    p_next: if *bank != 0 {
                        (&bank_info
                            as *const godray_model::vulkan::push_bank::PushConstantBankInfoNv)
                            .cast()
                    } else {
                        std::ptr::null()
                    },
                    offset: *offset,
                    data: HostAddressRangeConst {
                        address: patched.as_ptr().cast(),
                        size: patched.len(),
                    },
                };
                unsafe { push(buffer, &info) };
            }
            Command::BindShaders { stages, shaders } => {
                let bind = self
                    .realm()
                    .optional
                    .bind_shaders
                    .ok_or(Error::UnsupportedCommand("shader object binding"))?;
                let stages: Vec<vk::ShaderStageFlags> = stages
                    .iter()
                    .map(|stage| vk::ShaderStageFlags::from_raw(*stage))
                    .collect();
                let shaders: Vec<vk::ShaderEXT> = shaders
                    .iter()
                    .map(|id| {
                        if id.is_none() {
                            Ok(vk::ShaderEXT::null())
                        } else {
                            self.scene
                                .shader_objects
                                .get(id)
                                .copied()
                                .ok_or(Error::MissingObject(id.raw()))
                        }
                    })
                    .collect::<Result<_, _>>()?;
                unsafe {
                    bind(
                        buffer,
                        stages.len() as u32,
                        stages.as_ptr(),
                        shaders.as_ptr(),
                    )
                };
            }
            Command::PushDescriptorSet {
                bind_point,
                layout,
                set,
                bindings,
            } => {
                self.ensure_binding_layouts(buffer, bindings)?;
                let point = vk::PipelineBindPoint::from_raw(*bind_point as i32);
                crate::descriptor::push_descriptors(
                    &self.scene,
                    self.realm(),
                    capture,
                    buffer,
                    point,
                    *layout,
                    *set,
                    bindings,
                )?;
            }
            Command::BindVertexBuffers {
                first_binding,
                buffers: vertex_bindings,
            } => {
                if vertex_bindings
                    .iter()
                    .any(|binding| binding.address_flags != 0)
                {
                    let Some(call) = self.realm().optional.cmd_bind_vertex_buffers3 else {
                        return Err(Error::MissingExtension(
                            "vkCmdBindVertexBuffers3KHR, which replay needs to apply captured address flags",
                        ));
                    };
                    let mut infos = Vec::with_capacity(vertex_bindings.len());
                    for binding in vertex_bindings {
                        let size = binding.size.ok_or_else(|| {
                            Error::UnsupportedCapture(
                                "a vertex binding carrying address flags has no captured range size"
                                    .to_owned(),
                            )
                        })?;
                        infos.push(crate::address::BindVertexBuffer3Info {
                            s_type: crate::address::STRUCTURE_TYPE_BIND_VERTEX_BUFFER_3_INFO_KHR,
                            p_next: std::ptr::null(),
                            set_stride: u32::from(binding.stride.is_some()),
                            address_range: crate::address::StridedDeviceAddressRange {
                                address: self.scene.buffer_address(binding.buffer)?
                                    + binding.offset,
                                size,
                                stride: binding.stride.unwrap_or(0),
                            },
                            address_flags: binding.address_flags,
                        });
                    }
                    unsafe { call(buffer, *first_binding, infos.len() as u32, infos.as_ptr()) };
                } else {
                    let handles = vertex_bindings
                        .iter()
                        .map(|binding| self.scene.buffer(binding.buffer))
                        .collect::<Result<Vec<_>, _>>()?;
                    let offsets: Vec<u64> = vertex_bindings
                        .iter()
                        .map(|binding| binding.offset)
                        .collect();
                    let sizes =
                        optional_column(vertex_bindings.iter().map(|binding| binding.size))?;
                    let strides =
                        optional_column(vertex_bindings.iter().map(|binding| binding.stride))?;
                    if self.federation.device_api() >= vk::API_VERSION_1_3
                        || (sizes.is_none() && strides.is_none())
                    {
                        if self.federation.device_api() >= vk::API_VERSION_1_3 {
                            unsafe {
                                self.realm().device.cmd_bind_vertex_buffers2(
                                    buffer,
                                    *first_binding,
                                    &handles,
                                    &offsets,
                                    sizes.as_deref(),
                                    strides.as_deref(),
                                )
                            };
                        } else {
                            unsafe {
                                self.realm().device.cmd_bind_vertex_buffers(
                                    buffer,
                                    *first_binding,
                                    &handles,
                                    &offsets,
                                )
                            };
                        }
                    } else {
                        return Err(Error::MissingExtension(
                            "vkCmdBindVertexBuffers2, which the capture binds explicit vertex buffer sizes or strides with",
                        ));
                    }
                }
            }
            Command::BindIndexBuffer {
                buffer: index,
                offset,
                index_type,
                size,
                address_flags,
            } => {
                if *address_flags != 0 {
                    let Some(bind) = self.realm().optional.cmd_bind_index_buffer3 else {
                        return Err(Error::MissingExtension(
                            "vkCmdBindIndexBuffer3KHR, which replay needs to apply captured address flags",
                        ));
                    };
                    let size = (*size).ok_or_else(|| {
                        Error::UnsupportedCapture(
                            "an index binding carrying address flags has no captured range size"
                                .to_owned(),
                        )
                    })?;
                    let info = crate::address::BindIndexBuffer3Info {
                        s_type: crate::address::STRUCTURE_TYPE_BIND_INDEX_BUFFER_3_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*index)? + *offset,
                            size,
                        },
                        address_flags: *address_flags,
                        index_type: vk::IndexType::from_raw(*index_type as i32),
                    };
                    unsafe { bind(buffer, &info) };
                } else {
                    let handle = self.scene.buffer(*index)?;
                    match (size, self.realm().optional.bind_index_buffer2) {
                        (Some(size), Some(bind)) => unsafe {
                            bind(
                                buffer,
                                handle,
                                *offset,
                                *size,
                                vk::IndexType::from_raw(*index_type as i32),
                            )
                        },
                        (Some(_), None) => {
                            return Err(Error::MissingExtension(
                                "vkCmdBindIndexBuffer2, which the capture binds an explicit index range with",
                            ));
                        }
                        (None, _) => unsafe {
                            self.realm().device.cmd_bind_index_buffer(
                                buffer,
                                handle,
                                *offset,
                                vk::IndexType::from_raw(*index_type as i32),
                            )
                        },
                    };
                }
            }
            Command::PushConstants {
                layout,
                stages,
                offset,
                bank,
                data,
            } => {
                let Some(handle) = self.scene.pipeline_layouts.get(layout).copied() else {
                    return Err(Error::MissingObject(layout.raw()));
                };
                let mut patched = data.clone();
                self.patcher.relocate_push_constants(
                    *layout,
                    *stages,
                    *offset,
                    &mut patched,
                    self.recording_realm,
                )?;
                if *bank == 0 {
                    unsafe {
                        self.realm().device.cmd_push_constants(
                            buffer,
                            handle,
                            vk::ShaderStageFlags::from_raw(*stages),
                            *offset,
                            &patched,
                        )
                    };
                } else {
                    let Some(call) = self.realm().optional.cmd_push_constants2 else {
                        return Err(Error::MissingExtension(
                            "vkCmdPushConstants2KHR, which replay needs to push constants to a non-zero bank",
                        ));
                    };
                    let bank_info =
                        godray_model::vulkan::push_bank::PushConstantBankInfoNv {
                            s_type: godray_model::vulkan::push_bank::STRUCTURE_TYPE_PUSH_CONSTANT_BANK_INFO_NV,
                            p_next: std::ptr::null(),
                            bank: *bank,
                        };
                    let mut info = vk::PushConstantsInfoKHR::default()
                        .layout(handle)
                        .stage_flags(vk::ShaderStageFlags::from_raw(*stages))
                        .offset(*offset)
                        .values(&patched);
                    info.p_next = (&bank_info
                        as *const godray_model::vulkan::push_bank::PushConstantBankInfoNv)
                        .cast();
                    unsafe { call(buffer, &info) };
                }
            }
            Command::SetViewport {
                first,
                viewports,
                counted,
            } => {
                let mut values: Vec<vk::Viewport> = viewports.iter().map(viewport).collect();
                if let Some(viewport) = self.state_override.viewport {
                    let overridden = vk::Viewport {
                        x: viewport.x,
                        y: viewport.y,
                        width: viewport.width,
                        height: viewport.height,
                        min_depth: viewport.min_depth,
                        max_depth: viewport.max_depth,
                    };
                    if let Some(first_viewport) = values.first_mut() {
                        *first_viewport = overridden;
                    } else {
                        values.push(overridden);
                    }
                }
                if *counted {
                    match self.realm().optional.set_viewport_with_count {
                        Some(set) => unsafe { set(buffer, values.len() as u32, values.as_ptr()) },
                        None => {
                            return Err(Error::UnsupportedCommand("vkCmdSetViewportWithCount"));
                        }
                    }
                } else {
                    unsafe {
                        self.realm()
                            .device
                            .cmd_set_viewport(buffer, *first, &values)
                    }
                };
            }
            Command::SetScissor {
                first,
                scissors,
                counted,
            } => {
                let mut values: Vec<vk::Rect2D> = scissors.iter().map(scissor).collect();
                if let Some(scissor) = self.state_override.scissor {
                    let overridden = vk::Rect2D {
                        offset: vk::Offset2D {
                            x: scissor.left,
                            y: scissor.top,
                        },
                        extent: vk::Extent2D {
                            width: scissor.width(),
                            height: scissor.height(),
                        },
                    };
                    if let Some(first_scissor) = values.first_mut() {
                        *first_scissor = overridden;
                    } else {
                        values.push(overridden);
                    }
                }
                if *counted {
                    match self.realm().optional.set_scissor_with_count {
                        Some(set) => unsafe { set(buffer, values.len() as u32, values.as_ptr()) },
                        None => {
                            return Err(Error::UnsupportedCommand("vkCmdSetScissorWithCount"));
                        }
                    }
                } else {
                    unsafe { self.realm().device.cmd_set_scissor(buffer, *first, &values) };
                }
            }
            Command::SetDeviceMask { mask } => unsafe {
                self.realm().device.cmd_set_device_mask(buffer, *mask);
            },
            Command::Draw {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => unsafe {
                self.realm().device.cmd_draw(
                    buffer,
                    *vertex_count,
                    *instance_count,
                    *first_vertex,
                    *first_instance,
                )
            },
            Command::DrawIndexed {
                index_count,
                instance_count,
                first_index,
                vertex_offset,
                first_instance,
            } => unsafe {
                self.realm().device.cmd_draw_indexed(
                    buffer,
                    *index_count,
                    *instance_count,
                    *first_index,
                    *vertex_offset,
                    *first_instance,
                )
            },
            Command::DrawIndirect {
                buffer: args,
                offset,
                draw_count,
                stride,
                indexed,
                address_flags,
            } => {
                if *address_flags != 0 || u32::try_from(*stride).is_err() {
                    let call = match *indexed {
                        true => self.realm().optional.cmd_draw_indexed_indirect2,
                        false => self.realm().optional.cmd_draw_indirect2,
                    };
                    let Some(call) = call else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let element_bytes = if *indexed { 20 } else { 16 };
                    let info = crate::address::DrawIndirect2Info {
                        s_type: crate::address::STRUCTURE_TYPE_DRAW_INDIRECT_2_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::StridedDeviceAddressRange {
                            address: self.scene.buffer_address(*args)? + *offset,
                            size: buffer_range_size(
                                &self.scene,
                                *args,
                                *offset,
                                strided_command_span(*draw_count, *stride, element_bytes),
                            ),
                            stride: *stride,
                        },
                        address_flags: *address_flags,
                        draw_count: *draw_count,
                    };
                    unsafe { call(buffer, &info) };
                } else {
                    let handle = self.scene.buffer(*args)?;
                    let stride = legacy_stride(*stride)?;
                    if *indexed {
                        unsafe {
                            self.realm().device.cmd_draw_indexed_indirect(
                                buffer,
                                handle,
                                *offset,
                                *draw_count,
                                stride,
                            )
                        };
                    } else {
                        unsafe {
                            self.realm().device.cmd_draw_indirect(
                                buffer,
                                handle,
                                *offset,
                                *draw_count,
                                stride,
                            )
                        };
                    }
                }
            }
            Command::BindTransformFeedbackBuffers {
                first_binding,
                buffers,
            } => {
                if buffers.iter().any(|binding| binding.address_flags != 0) {
                    let Some(bind) = self.realm().optional.cmd_bind_transform_feedback_buffers2
                    else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let mut infos = Vec::with_capacity(buffers.len());
                    for binding in buffers {
                        let size = binding.size.ok_or_else(|| {
                            Error::UnsupportedCapture(
                                "a transform feedback binding carrying address flags has no captured range size"
                                    .to_owned(),
                            )
                        })?;
                        infos.push(crate::address::BindTransformFeedbackBuffer2Info {
                            s_type: crate::address::STRUCTURE_TYPE_BIND_TRANSFORM_FEEDBACK_BUFFER_2_INFO_EXT,
                            p_next: std::ptr::null(),
                            address_range: crate::address::DeviceAddressRange {
                                address: self.scene.buffer_address(binding.buffer)?
                                    + binding.offset,
                                size,
                            },
                            address_flags: binding.address_flags,
                        });
                    }
                    unsafe { bind(buffer, *first_binding, infos.len() as u32, infos.as_ptr()) };
                } else {
                    let Some(bind) = self.realm().optional.cmd_bind_transform_feedback_buffers
                    else {
                        return Err(Error::UnsupportedCommand("transform feedback binding"));
                    };
                    let mut handles = Vec::with_capacity(buffers.len());
                    let mut offsets = Vec::with_capacity(buffers.len());
                    let mut sizes = Vec::with_capacity(buffers.len());
                    for binding in buffers {
                        handles.push(self.scene.buffer(binding.buffer)?);
                        offsets.push(binding.offset);
                        sizes.push(binding.size.unwrap_or(u64::MAX));
                    }
                    unsafe {
                        bind(
                            buffer,
                            *first_binding,
                            buffers.len() as u32,
                            handles.as_ptr(),
                            offsets.as_ptr(),
                            sizes.as_ptr(),
                        )
                    };
                }
            }
            Command::BeginTransformFeedback {
                first_counter,
                counters,
            } => {
                if counters.iter().any(|counter| counter.address_flags != 0) {
                    let Some(begin) = self.realm().optional.cmd_begin_transform_feedback2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let mut infos = Vec::with_capacity(counters.len());
                    for counter in counters {
                        infos.push(crate::address::BindTransformFeedbackBuffer2Info {
                            s_type: crate::address::STRUCTURE_TYPE_BIND_TRANSFORM_FEEDBACK_BUFFER_2_INFO_EXT,
                            p_next: std::ptr::null(),
                            address_range: crate::address::DeviceAddressRange {
                                address: self.scene.buffer_address(counter.buffer)?
                                    + counter.offset,
                                size: 4,
                            },
                            address_flags: counter.address_flags,
                        });
                    }
                    unsafe { begin(buffer, *first_counter, infos.len() as u32, infos.as_ptr()) };
                } else {
                    let Some(begin) = self.realm().optional.cmd_begin_transform_feedback else {
                        return Err(Error::UnsupportedCommand("transform feedback begin"));
                    };
                    let (handles, offsets) = self.transform_feedback_counters(counters)?;
                    let handles_ptr = match counters.is_empty() {
                        true => std::ptr::null(),
                        false => handles.as_ptr(),
                    };
                    let offsets_ptr = match counters.is_empty() {
                        true => std::ptr::null(),
                        false => offsets.as_ptr(),
                    };
                    unsafe {
                        begin(
                            buffer,
                            *first_counter,
                            counters.len() as u32,
                            handles_ptr,
                            offsets_ptr,
                        )
                    };
                }
            }
            Command::EndTransformFeedback {
                first_counter,
                counters,
            } => {
                if counters.iter().any(|counter| counter.address_flags != 0) {
                    let Some(end) = self.realm().optional.cmd_end_transform_feedback2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let mut infos = Vec::with_capacity(counters.len());
                    for counter in counters {
                        infos.push(crate::address::BindTransformFeedbackBuffer2Info {
                            s_type: crate::address::STRUCTURE_TYPE_BIND_TRANSFORM_FEEDBACK_BUFFER_2_INFO_EXT,
                            p_next: std::ptr::null(),
                            address_range: crate::address::DeviceAddressRange {
                                address: self.scene.buffer_address(counter.buffer)?
                                    + counter.offset,
                                size: 4,
                            },
                            address_flags: counter.address_flags,
                        });
                    }
                    unsafe { end(buffer, *first_counter, infos.len() as u32, infos.as_ptr()) };
                } else {
                    let Some(end) = self.realm().optional.cmd_end_transform_feedback else {
                        return Err(Error::UnsupportedCommand("transform feedback end"));
                    };
                    let (handles, offsets) = self.transform_feedback_counters(counters)?;
                    let handles_ptr = match counters.is_empty() {
                        true => std::ptr::null(),
                        false => handles.as_ptr(),
                    };
                    let offsets_ptr = match counters.is_empty() {
                        true => std::ptr::null(),
                        false => offsets.as_ptr(),
                    };
                    unsafe {
                        end(
                            buffer,
                            *first_counter,
                            counters.len() as u32,
                            handles_ptr,
                            offsets_ptr,
                        )
                    };
                }
            }
            Command::DrawIndirectByteCount {
                instance_count,
                first_instance,
                counter,
                counter_offset,
                counter_value_offset,
                vertex_stride,
                address_flags,
            } => {
                if *address_flags != 0 {
                    let Some(draw) = self.realm().optional.cmd_draw_indirect_byte_count2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let info = crate::address::BindTransformFeedbackBuffer2Info {
                        s_type:
                            crate::address::STRUCTURE_TYPE_BIND_TRANSFORM_FEEDBACK_BUFFER_2_INFO_EXT,
                        p_next: std::ptr::null(),
                        address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*counter)? + *counter_offset,
                            size: buffer_range_size(&self.scene, *counter, *counter_offset, 4),
                        },
                        address_flags: *address_flags,
                    };
                    unsafe {
                        draw(
                            buffer,
                            *instance_count,
                            *first_instance,
                            &info,
                            *counter_value_offset,
                            *vertex_stride,
                        )
                    };
                } else {
                    let Some(draw) = self.realm().optional.cmd_draw_indirect_byte_count else {
                        return Err(Error::UnsupportedCommand(
                            "transform feedback byte count draw",
                        ));
                    };
                    let handle = self.scene.buffer(*counter)?;
                    unsafe {
                        draw(
                            buffer,
                            *instance_count,
                            *first_instance,
                            handle,
                            *counter_offset,
                            *counter_value_offset,
                            *vertex_stride,
                        )
                    };
                }
            }
            Command::DrawMulti {
                draws,
                instances,
                first_instance,
            } => {
                let Some(call) = self.realm().optional.draw_multi else {
                    return Err(Error::UnsupportedCommand("multi draw"));
                };
                let values: Vec<vk::MultiDrawInfoEXT> = draws
                    .iter()
                    .map(|draw| vk::MultiDrawInfoEXT {
                        first_vertex: draw.first,
                        vertex_count: draw.count,
                    })
                    .collect();
                unsafe {
                    call(
                        buffer,
                        values.len() as u32,
                        values.as_ptr(),
                        *instances,
                        *first_instance,
                        std::mem::size_of::<vk::MultiDrawInfoEXT>() as u32,
                    )
                };
            }
            Command::DrawMultiIndexed {
                draws,
                instances,
                first_instance,
                vertex_offset,
            } => {
                let Some(call) = self.realm().optional.draw_multi_indexed else {
                    return Err(Error::UnsupportedCommand("multi draw indexed"));
                };
                let values: Vec<vk::MultiDrawIndexedInfoEXT> = draws
                    .iter()
                    .map(|draw| vk::MultiDrawIndexedInfoEXT {
                        first_index: draw.first_index,
                        index_count: draw.index_count,
                        vertex_offset: draw.vertex_offset,
                    })
                    .collect();
                let offset = vertex_offset
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref);
                unsafe {
                    call(
                        buffer,
                        values.len() as u32,
                        values.as_ptr(),
                        *instances,
                        *first_instance,
                        std::mem::size_of::<vk::MultiDrawIndexedInfoEXT>() as u32,
                        offset,
                    )
                };
            }
            Command::WriteBufferMarker {
                stage,
                buffer: target,
                offset,
                marker,
            } => {
                let Some(call) = self.realm().optional.write_buffer_marker else {
                    return Err(Error::UnsupportedCommand("buffer marker"));
                };
                let handle = self.scene.buffer(*target)?;
                unsafe {
                    call(
                        buffer,
                        vk::PipelineStageFlags::from_raw(*stage),
                        handle,
                        *offset,
                        *marker,
                    )
                };
            }
            Command::WriteBufferMarker2 {
                stage,
                buffer: target,
                offset,
                marker,
            } => {
                let Some(call) = self.realm().optional.write_buffer_marker2 else {
                    return Err(Error::UnsupportedCommand("synchronization2 buffer marker"));
                };
                let handle = self.scene.buffer(*target)?;
                unsafe {
                    call(
                        buffer,
                        vk::PipelineStageFlags2::from_raw(*stage),
                        handle,
                        *offset,
                        *marker,
                    )
                };
            }
            Command::OpticalFlowExecute {
                session,
                flags,
                regions,
            } => {
                let call = self
                    .realm()
                    .optional
                    .cmd_optical_flow_execute
                    .ok_or(Error::MissingExtension("VK_NV_optical_flow"))?;
                let session_handle = self.scene.optical_flow_session(*session)?;
                let native_regions: Vec<vk::Rect2D> = regions
                    .iter()
                    .map(|region| vk::Rect2D {
                        offset: vk::Offset2D {
                            x: region.offset[0],
                            y: region.offset[1],
                        },
                        extent: vk::Extent2D {
                            width: region.extent[0],
                            height: region.extent[1],
                        },
                    })
                    .collect();
                let mut info = vk::OpticalFlowExecuteInfoNV::default()
                    .flags(vk::OpticalFlowExecuteFlagsNV::from_raw(*flags));
                if native_regions.is_empty() {
                    info.p_regions = std::ptr::null();
                } else {
                    info = info.regions(&native_regions);
                }
                unsafe { call(buffer, session_handle, &info) };
            }
            Command::BeginVideoCoding { info } => {
                crate::video::begin(self.realm(), &self.scene, buffer, info)?;
            }
            Command::ControlVideoCoding { info } => {
                crate::video::control(self.realm(), buffer, info)?;
            }
            Command::DecodeVideo { info } => {
                crate::video::decode(self.realm(), &self.scene, buffer, info)?;
            }
            Command::EncodeVideo { info } => {
                crate::video::encode(self.realm(), &self.scene, buffer, info)?;
            }
            Command::EndVideoCoding { flags } => {
                crate::video::end(self.realm(), buffer, *flags)?;
            }
            Command::BeginShaderInstrumentation { instrumentation } => {
                let Some(call) = self.realm().optional.cmd_begin_shader_instrumentation_arm else {
                    return Err(Error::MissingExtension("VK_ARM_shader_instrumentation"));
                };
                let handle = self.scene.shader_instrumentation(*instrumentation)?;
                unsafe { call(buffer, handle) };
            }
            Command::EndShaderInstrumentation => {
                let Some(call) = self.realm().optional.cmd_end_shader_instrumentation_arm else {
                    return Err(Error::MissingExtension("VK_ARM_shader_instrumentation"));
                };
                unsafe { call(buffer) };
            }
            Command::BeginGpaSession { session } => {
                let Some(call) = self.realm().optional.cmd_begin_gpa_session_amd else {
                    return Err(Error::MissingExtension("VK_AMD_gpa_interface"));
                };
                let context = self.federation.realm(self.recording_realm);
                let handle = self.scene.gpa_session(context, *session)?;
                let result = unsafe { call(buffer, handle) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdBeginGpaSessionAMD",
                        source: result,
                    });
                }
            }
            Command::EndGpaSession { session } => {
                let Some(call) = self.realm().optional.cmd_end_gpa_session_amd else {
                    return Err(Error::MissingExtension("VK_AMD_gpa_interface"));
                };
                let context = self.federation.realm(self.recording_realm);
                let handle = self.scene.gpa_session(context, *session)?;
                let result = unsafe { call(buffer, handle) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdEndGpaSessionAMD",
                        source: result,
                    });
                }
                self.scene.create_gpa_clones(context, *session)?;
            }
            Command::BeginGpaSample {
                session,
                info,
                sample_id,
            } => {
                let Some(call) = self.realm().optional.cmd_begin_gpa_sample_amd else {
                    return Err(Error::MissingExtension("VK_AMD_gpa_interface"));
                };
                let context = self.federation.realm(self.recording_realm);
                let handle = self.scene.gpa_session(context, *session)?;
                let counters: Vec<godray_model::vulkan::gpa::GpaPerfCounterAmd> = info
                    .perf_counters
                    .iter()
                    .map(|counter| godray_model::vulkan::gpa::GpaPerfCounterAmd {
                        block_type: counter.block_type as i32,
                        block_instance: counter.block_instance,
                        event_id: counter.event_id,
                    })
                    .collect();
                let raw = godray_model::vulkan::gpa::GpaSampleBeginInfoAmd {
                    s_type: godray_model::vulkan::gpa::STRUCTURE_TYPE_GPA_SAMPLE_BEGIN_INFO_AMD,
                    p_next: std::ptr::null(),
                    sample_type: info.sample_type as i32,
                    sample_internal_operations: u32::from(info.sample_internal_operations),
                    cache_flush_on_counter_collection: u32::from(
                        info.cache_flush_on_counter_collection,
                    ),
                    sq_shader_mask_enable: u32::from(info.sq_shader_mask_enable),
                    sq_shader_mask: info.sq_shader_mask,
                    perf_counter_count: counters.len() as u32,
                    p_perf_counters: if counters.is_empty() {
                        std::ptr::null()
                    } else {
                        counters.as_ptr()
                    },
                    streaming_perf_trace_sample_interval: info.streaming_perf_trace_sample_interval,
                    perf_counter_device_memory_limit: info.perf_counter_device_memory_limit,
                    sq_thread_trace_enable: u32::from(info.sq_thread_trace_enable),
                    sq_thread_trace_suppress_instruction_tokens: u32::from(
                        info.sq_thread_trace_suppress_instruction_tokens,
                    ),
                    sq_thread_trace_device_memory_limit: info.sq_thread_trace_device_memory_limit,
                    timing_pre_sample: info.timing_pre_sample,
                    timing_post_sample: info.timing_post_sample,
                };
                let mut replayed_id = 0u32;
                let result = unsafe { call(buffer, handle, &raw, &mut replayed_id) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdBeginGpaSampleAMD",
                        source: result,
                    });
                }
                self.gpa_samples.insert((*session, *sample_id), replayed_id);
            }
            Command::EndGpaSample { session, sample_id } => {
                let Some(call) = self.realm().optional.cmd_end_gpa_sample_amd else {
                    return Err(Error::MissingExtension("VK_AMD_gpa_interface"));
                };
                let context = self.federation.realm(self.recording_realm);
                let handle = self.scene.gpa_session(context, *session)?;
                let replayed_id = self
                    .gpa_samples
                    .get(&(*session, *sample_id))
                    .copied()
                    .unwrap_or(*sample_id);
                unsafe { call(buffer, handle, replayed_id) };
            }
            Command::CopyGpaSessionResults { session } => {
                let Some(call) = self.realm().optional.cmd_copy_gpa_session_results_amd else {
                    return Err(Error::MissingExtension("VK_AMD_gpa_interface"));
                };
                let context = self.federation.realm(self.recording_realm);
                let handle = self.scene.gpa_session(context, *session)?;
                unsafe { call(buffer, handle) };
            }
            Command::CudaLaunchKernel {
                function,
                grid,
                block,
                shared_mem_bytes,
                params,
                extras,
                ..
            } => {
                let Some(call) = self.realm().optional.cmd_cuda_launch_kernel_nv else {
                    return Err(Error::MissingExtension("VK_NV_cuda_kernel_launch"));
                };
                let handle = self.scene.cuda_function(*function)?;
                let mut patched = params.clone();
                for param in &mut patched {
                    self.patcher
                        .relocate_addresses(param, 0, self.recording_realm)?;
                }
                let pointers: Vec<*const std::ffi::c_void> = patched
                    .iter()
                    .map(|param| param.as_ptr().cast::<std::ffi::c_void>())
                    .collect();
                let mut extra_params = extras.as_ref().map(|extras| extras.params.clone());
                let extra_size = extras.as_ref().map_or(0, |extras| extras.params.len());
                let extra_config = if let Some(buffer) = extra_params.as_mut() {
                    if buffer.is_empty() {
                        buffer.push(0);
                    }
                    self.patcher
                        .relocate_addresses(buffer, 0, self.recording_realm)?;
                    [
                        std::ptr::without_provenance::<std::ffi::c_void>(1),
                        buffer.as_ptr().cast::<std::ffi::c_void>(),
                        std::ptr::without_provenance::<std::ffi::c_void>(2),
                        (&raw const extra_size).cast::<std::ffi::c_void>(),
                        std::ptr::null(),
                    ]
                } else {
                    [std::ptr::null(); 5]
                };
                let info = vk::CudaLaunchInfoNV {
                    function: handle,
                    grid_dim_x: grid[0],
                    grid_dim_y: grid[1],
                    grid_dim_z: grid[2],
                    block_dim_x: block[0],
                    block_dim_y: block[1],
                    block_dim_z: block[2],
                    shared_mem_bytes: *shared_mem_bytes,
                    param_count: pointers.len(),
                    p_params: if pointers.is_empty() {
                        std::ptr::null()
                    } else {
                        pointers.as_ptr()
                    },
                    extra_count: extras.as_ref().map_or(0, |extras| extras.count),
                    p_extras: if extras.is_some() {
                        extra_config.as_ptr()
                    } else {
                        std::ptr::null()
                    },
                    ..Default::default()
                };
                unsafe { call(buffer, &info) };
            }
            Command::CuLaunchKernel {
                function,
                grid,
                block,
                shared_mem_bytes,
                params,
                extras,
                ..
            } => {
                let Some(call) = self.realm().optional.cmd_cu_launch_kernel_nvx else {
                    return Err(Error::MissingExtension("VK_NVX_binary_import"));
                };
                let handle = self.scene.cu_function(*function)?;
                let mut patched = params.clone();
                for param in &mut patched {
                    self.patcher
                        .relocate_addresses(param, 0, self.recording_realm)?;
                }
                let pointers: Vec<*const std::ffi::c_void> = patched
                    .iter()
                    .map(|param| param.as_ptr().cast::<std::ffi::c_void>())
                    .collect();
                let mut extra_params = extras.as_ref().map(|extras| extras.params.clone());
                let extra_size = extras.as_ref().map_or(0, |extras| extras.params.len());
                let extra_config = if let Some(buffer) = extra_params.as_mut() {
                    if buffer.is_empty() {
                        buffer.push(0);
                    }
                    self.patcher
                        .relocate_addresses(buffer, 0, self.recording_realm)?;
                    [
                        std::ptr::without_provenance::<std::ffi::c_void>(1),
                        buffer.as_ptr().cast::<std::ffi::c_void>(),
                        std::ptr::without_provenance::<std::ffi::c_void>(2),
                        (&raw const extra_size).cast::<std::ffi::c_void>(),
                        std::ptr::null(),
                    ]
                } else {
                    [std::ptr::null(); 5]
                };
                let info = vk::CuLaunchInfoNVX {
                    function: handle,
                    grid_dim_x: grid[0],
                    grid_dim_y: grid[1],
                    grid_dim_z: grid[2],
                    block_dim_x: block[0],
                    block_dim_y: block[1],
                    block_dim_z: block[2],
                    shared_mem_bytes: *shared_mem_bytes,
                    param_count: pointers.len(),
                    p_params: if pointers.is_empty() {
                        std::ptr::null()
                    } else {
                        pointers.as_ptr()
                    },
                    extra_count: extras.as_ref().map_or(0, |extras| extras.count),
                    p_extras: if extras.is_some() {
                        extra_config.as_ptr()
                    } else {
                        std::ptr::null()
                    },
                    ..Default::default()
                };
                unsafe { call(buffer, &info) };
            }
            Command::ConvertCooperativeVectorMatrix { conversions } => {
                let Some(call) = self.realm().optional.cmd_convert_cooperative_vector_matrix else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_cooperative_vector or VK_NV_cooperative_vector",
                    ));
                };
                let mut dst_sizes = Vec::with_capacity(conversions.len());
                for conversion in conversions {
                    let dst_size = usize::try_from(conversion.destination_size)
                        .map_err(|_| Error::UnsupportedCapture(
                            "a cooperative vector conversion destination size exceeds this host's address space".to_owned(),
                        ))?;
                    dst_sizes.push(dst_size);
                }
                let mut built = Vec::with_capacity(conversions.len());
                for (conversion, dst_size) in conversions.iter().zip(dst_sizes.iter_mut()) {
                    let source = self.scene.buffer_address(conversion.source.buffer)?
                        + conversion.source.offset;
                    let destination = self.scene.buffer_address(conversion.destination.buffer)?
                        + conversion.destination.offset;
                    let src_size = usize::try_from(conversion.source_size)
                        .map_err(|_| Error::UnsupportedCapture(
                            "a cooperative vector conversion source size exceeds this host's address space".to_owned(),
                        ))?;
                    built.push(crate::address::ConvertCooperativeVectorMatrixInfo {
                        s_type: crate::address::STRUCTURE_TYPE_CONVERT_COOPERATIVE_VECTOR_MATRIX_INFO,
                        p_next: std::ptr::null(),
                        src_size,
                        src_data: source,
                        p_dst_size: dst_size,
                        dst_data: destination,
                        src_component_type: conversion.source_component_type as i32,
                        dst_component_type: conversion.destination_component_type as i32,
                        num_rows: conversion.num_rows,
                        num_columns: conversion.num_columns,
                        src_layout: conversion.source_layout as i32,
                        src_stride: usize::try_from(conversion.source_stride).map_err(|_| {
                            Error::UnsupportedCapture(
                                "a cooperative vector conversion source stride exceeds this host's address space".to_owned(),
                            )
                        })?,
                        dst_layout: conversion.destination_layout as i32,
                        dst_stride: usize::try_from(conversion.destination_stride).map_err(|_| {
                            Error::UnsupportedCapture(
                                "a cooperative vector conversion destination stride exceeds this host's address space".to_owned(),
                            )
                        })?,
                    });
                }
                unsafe { call(buffer, built.len() as u32, built.as_ptr()) };
            }
            Command::CopyMemoryIndirect {
                commands,
                copy_count,
                stride,
                source_flags,
                destination_flags,
                range_size,
            } => {
                let address = self.scene.slice_address(commands)?;
                match range_size {
                    Some(size) => {
                        let Some(call) = self.realm().optional.cmd_copy_memory_indirect_khr else {
                            return Err(Error::MissingExtension("VK_KHR_copy_memory_indirect"));
                        };
                        let info = crate::address::CopyMemoryIndirectInfoKhr {
                            s_type: crate::address::STRUCTURE_TYPE_COPY_MEMORY_INDIRECT_INFO_KHR,
                            p_next: std::ptr::null(),
                            src_copy_flags: *source_flags,
                            dst_copy_flags: *destination_flags,
                            copy_count: *copy_count,
                            copy_address_range: crate::address::StridedDeviceAddressRange {
                                address,
                                size: *size,
                                stride: *stride,
                            },
                        };
                        unsafe { call(buffer, &info) };
                    }
                    None => {
                        let Some(call) = self.realm().optional.cmd_copy_memory_indirect_nv else {
                            return Err(Error::MissingExtension("VK_NV_copy_memory_indirect"));
                        };
                        let stride = u32::try_from(*stride).map_err(|_| {
                            Error::UnsupportedCapture(
                                "an indirect memory copy stride exceeds 32 bits".to_owned(),
                            )
                        })?;
                        unsafe { call(buffer, address, *copy_count, stride) };
                    }
                }
            }
            Command::CopyMemoryToImageIndirect {
                commands,
                copy_count,
                stride,
                source_flags,
                range_size,
                image,
                image_layout: destination_layout,
                subresources,
            } => {
                let image_id = *image;
                let handle = self.scene.image(image_id)?;
                for subresource in subresources {
                    self.ensure_image_layout(
                        buffer,
                        image_id,
                        &Self::subresource_layout_range(subresource),
                        *destination_layout,
                    )?;
                }
                let address = self.scene.slice_address(commands)?;
                let native: Vec<vk::ImageSubresourceLayers> = subresources
                    .iter()
                    .map(|subresource| vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::from_raw(subresource.aspect),
                        mip_level: subresource.mip_level,
                        base_array_layer: subresource.base_array_layer,
                        layer_count: subresource.layer_count,
                    })
                    .collect();
                let pointer = if native.is_empty() {
                    std::ptr::null()
                } else {
                    native.as_ptr()
                };
                match range_size {
                    Some(size) => {
                        let Some(call) =
                            self.realm().optional.cmd_copy_memory_to_image_indirect_khr
                        else {
                            return Err(Error::MissingExtension("VK_KHR_copy_memory_indirect"));
                        };
                        let info = crate::address::CopyMemoryToImageIndirectInfoKhr {
                            s_type:
                                crate::address::STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INDIRECT_INFO_KHR,
                            p_next: std::ptr::null(),
                            src_copy_flags: *source_flags,
                            copy_count: *copy_count,
                            copy_address_range: crate::address::StridedDeviceAddressRange {
                                address,
                                size: *size,
                                stride: *stride,
                            },
                            dst_image: handle,
                            dst_image_layout: image_layout(*destination_layout),
                            p_image_subresources: pointer,
                        };
                        unsafe { call(buffer, &info) };
                    }
                    None => {
                        let Some(call) = self.realm().optional.cmd_copy_memory_to_image_indirect_nv
                        else {
                            return Err(Error::MissingExtension("VK_NV_copy_memory_indirect"));
                        };
                        let stride = u32::try_from(*stride).map_err(|_| {
                            Error::UnsupportedCapture(
                                "an indirect memory to image copy stride exceeds 32 bits"
                                    .to_owned(),
                            )
                        })?;
                        unsafe {
                            call(
                                buffer,
                                address,
                                *copy_count,
                                stride,
                                handle,
                                image_layout(*destination_layout),
                                pointer,
                            )
                        };
                    }
                }
            }
            Command::DecompressMemory { regions } => {
                if regions.is_empty() {
                    return Ok(());
                }
                let mut native = Vec::with_capacity(regions.len());
                for region in regions {
                    let source = self.scene.slice_address(&region.source)?;
                    let destination = self.scene.slice_address(&region.destination)?;
                    native.push(crate::address::DecompressMemoryRegionNv {
                        src_address: source,
                        dst_address: destination,
                        compressed_size: region.compressed_size,
                        decompressed_size: region.decompressed_size,
                        decompression_method: region.method,
                    });
                }
                let uniform = regions
                    .first()
                    .map(|region| region.method)
                    .filter(|method| regions.iter().all(|region| region.method == *method));
                if let (Some(method), Some(call)) =
                    (uniform, self.realm().optional.cmd_decompress_memory_ext)
                {
                    let ext: Vec<crate::address::DecompressMemoryRegionExt> = native
                        .iter()
                        .map(|region| crate::address::DecompressMemoryRegionExt {
                            src_address: region.src_address,
                            dst_address: region.dst_address,
                            compressed_size: region.compressed_size,
                            decompressed_size: region.decompressed_size,
                        })
                        .collect();
                    let info = crate::address::DecompressMemoryInfoExt {
                        s_type: crate::address::STRUCTURE_TYPE_DECOMPRESS_MEMORY_INFO_EXT,
                        p_next: std::ptr::null(),
                        decompression_method: method,
                        region_count: ext.len() as u32,
                        p_regions: ext.as_ptr(),
                    };
                    unsafe { call(buffer, &info) };
                } else if let Some(call) = self.realm().optional.cmd_decompress_memory_nv {
                    unsafe { call(buffer, native.len() as u32, native.as_ptr()) };
                } else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_memory_decompression or VK_NV_memory_decompression",
                    ));
                }
            }
            Command::DecompressMemoryIndirect {
                commands,
                count,
                stride,
                method,
                max_count,
            } => {
                let commands_address = self.scene.slice_address(commands)?;
                let count_address = self.scene.slice_address(count)?;
                match (method, max_count) {
                    (Some(method), Some(maximum)) => {
                        let Some(call) = self
                            .realm()
                            .optional
                            .cmd_decompress_memory_indirect_count_ext
                        else {
                            return Err(Error::MissingExtension("VK_EXT_memory_decompression"));
                        };
                        unsafe {
                            call(
                                buffer,
                                *method,
                                commands_address,
                                count_address,
                                *maximum,
                                *stride,
                            )
                        };
                    }
                    (None, None) => {
                        let Some(call) = self
                            .realm()
                            .optional
                            .cmd_decompress_memory_indirect_count_nv
                        else {
                            return Err(Error::MissingExtension("VK_NV_memory_decompression"));
                        };
                        unsafe { call(buffer, commands_address, count_address, *stride) };
                    }
                    _ => {
                        return Err(Error::UnsupportedCapture(
                            "an indirect memory decompression mixes EXT and NV parameters"
                                .to_owned(),
                        ));
                    }
                }
            }
            Command::SetPerformanceMarkerIntel { marker } => {
                let Some(call) = self.realm().optional.cmd_set_performance_marker_intel else {
                    return Err(Error::MissingExtension("VK_INTEL_performance_query"));
                };
                let info = crate::context::PerformanceMarkerInfoIntel {
                    s_type: crate::context::STRUCTURE_TYPE_PERFORMANCE_MARKER_INFO_INTEL,
                    p_next: std::ptr::null(),
                    marker: *marker,
                };
                let result = unsafe { call(buffer, &info) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdSetPerformanceMarkerINTEL",
                        source: result,
                    });
                }
            }
            Command::SetPerformanceOverrideIntel {
                ty,
                enable,
                parameter,
            } => {
                let Some(call) = self.realm().optional.cmd_set_performance_override_intel else {
                    return Err(Error::MissingExtension("VK_INTEL_performance_query"));
                };
                let info = crate::context::PerformanceOverrideInfoIntel {
                    s_type: crate::context::STRUCTURE_TYPE_PERFORMANCE_OVERRIDE_INFO_INTEL,
                    p_next: std::ptr::null(),
                    ty: *ty as i32,
                    enable: u32::from(*enable),
                    parameter: *parameter,
                };
                let result = unsafe { call(buffer, &info) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdSetPerformanceOverrideINTEL",
                        source: result,
                    });
                }
            }
            Command::SetPerformanceStreamMarkerIntel { marker } => {
                let Some(call) = self
                    .realm()
                    .optional
                    .cmd_set_performance_stream_marker_intel
                else {
                    return Err(Error::MissingExtension("VK_INTEL_performance_query"));
                };
                let info = crate::context::PerformanceStreamMarkerInfoIntel {
                    s_type: crate::context::STRUCTURE_TYPE_PERFORMANCE_STREAM_MARKER_INFO_INTEL,
                    p_next: std::ptr::null(),
                    marker: *marker,
                };
                let result = unsafe { call(buffer, &info) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkCmdSetPerformanceStreamMarkerINTEL",
                        source: result,
                    });
                }
            }
            Command::SetCheckpoint { marker } => {
                let Some(call) = self.realm().optional.cmd_set_checkpoint_nv else {
                    return Err(Error::MissingExtension(
                        "VK_NV_device_diagnostic_checkpoints",
                    ));
                };
                unsafe { call(buffer, *marker as usize as *const std::ffi::c_void) };
            }
            Command::BindInvocationMask { view, layout } => {
                let Some(call) = self.realm().optional.cmd_bind_invocation_mask_huawei else {
                    return Err(Error::MissingExtension("VK_HUAWEI_invocation_mask"));
                };
                let handle = if view.is_none() {
                    vk::ImageView::null()
                } else {
                    self.scene.view(*view)?
                };
                let layout = crate::context::image_layout(*layout);
                unsafe { call(buffer, handle, layout) };
            }
            Command::DrawCluster { group_count } => {
                let Some(call) = self.realm().optional.cmd_draw_cluster_huawei else {
                    return Err(Error::MissingExtension("VK_HUAWEI_cluster_culling_shader"));
                };
                unsafe { call(buffer, group_count[0], group_count[1], group_count[2]) };
            }
            Command::DrawClusterIndirect {
                buffer: source,
                offset,
            } => {
                let Some(call) = self.realm().optional.cmd_draw_cluster_indirect_huawei else {
                    return Err(Error::MissingExtension("VK_HUAWEI_cluster_culling_shader"));
                };
                let handle = self.scene.buffer(*source)?;
                unsafe { call(buffer, handle, *offset) };
            }
            Command::SubpassShading => {
                let Some(call) = self.realm().optional.cmd_subpass_shading_huawei else {
                    return Err(Error::MissingExtension("VK_HUAWEI_subpass_shading"));
                };
                unsafe { call(buffer) };
            }
            Command::BeginPerTileExecution => {
                let Some(call) = self.realm().optional.cmd_begin_per_tile_execution_qcom else {
                    return Err(Error::MissingExtension("VK_QCOM_tile_shading"));
                };
                let info = crate::address::PerTileBeginInfoQcom {
                    s_type: crate::address::STRUCTURE_TYPE_PER_TILE_BEGIN_INFO_QCOM,
                    p_next: std::ptr::null(),
                };
                unsafe { call(buffer, &info) };
            }
            Command::EndPerTileExecution => {
                let Some(call) = self.realm().optional.cmd_end_per_tile_execution_qcom else {
                    return Err(Error::MissingExtension("VK_QCOM_tile_shading"));
                };
                let info = crate::address::PerTileEndInfoQcom {
                    s_type: crate::address::STRUCTURE_TYPE_PER_TILE_END_INFO_QCOM,
                    p_next: std::ptr::null(),
                };
                unsafe { call(buffer, &info) };
            }
            Command::DispatchTile => {
                let Some(call) = self.realm().optional.cmd_dispatch_tile_qcom else {
                    return Err(Error::MissingExtension("VK_QCOM_tile_shading"));
                };
                let info = crate::address::DispatchTileInfoQcom {
                    s_type: crate::address::STRUCTURE_TYPE_DISPATCH_TILE_INFO_QCOM,
                    p_next: std::ptr::null(),
                };
                unsafe { call(buffer, &info) };
            }
            Command::BindTileMemory { memory } => {
                let Some(call) = self.realm().optional.cmd_bind_tile_memory_qcom else {
                    return Err(Error::MissingExtension("VK_QCOM_tile_memory_heap"));
                };
                let handle = match memory {
                    Some(memory) => self.scene.memory(*memory)?,
                    None => vk::DeviceMemory::null(),
                };
                let info = crate::address::TileMemoryBindInfoQcom {
                    s_type: crate::address::STRUCTURE_TYPE_TILE_MEMORY_BIND_INFO_QCOM,
                    p_next: std::ptr::null(),
                    memory: handle,
                };
                unsafe { call(buffer, &info) };
            }
            Command::CopyMemory { regions } => {
                let Some(call) = self.realm().optional.cmd_copy_memory else {
                    return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                };
                let mut built = Vec::with_capacity(regions.len());
                for region in regions {
                    let source =
                        self.scene.buffer_address(region.source.buffer)? + region.source.offset;
                    let destination = self.scene.buffer_address(region.destination.buffer)?
                        + region.destination.offset;
                    built.push(crate::address::DeviceMemoryCopy {
                        s_type: crate::address::STRUCTURE_TYPE_DEVICE_MEMORY_COPY,
                        p_next: std::ptr::null(),
                        src_range: crate::address::DeviceAddressRange {
                            address: source,
                            size: region.source_size,
                        },
                        src_flags: region.source_flags,
                        dst_range: crate::address::DeviceAddressRange {
                            address: destination,
                            size: region.destination_size,
                        },
                        dst_flags: region.destination_flags,
                    });
                }
                let info = crate::address::CopyDeviceMemoryInfo {
                    s_type: crate::address::STRUCTURE_TYPE_COPY_DEVICE_MEMORY_INFO,
                    p_next: std::ptr::null(),
                    region_count: built.len() as u32,
                    p_regions: built.as_ptr(),
                };
                unsafe { call(buffer, &info) };
            }
            Command::CopyMemoryImage {
                image,
                to_image,
                regions,
            } => {
                let image_id = *image;
                let handle = self.scene.image(image_id)?;
                for region in regions {
                    self.ensure_image_layout(
                        buffer,
                        image_id,
                        &Self::subresource_layout_range(&region.image_subresource),
                        region.image_layout,
                    )?;
                }
                let mut built = Vec::with_capacity(regions.len());
                for region in regions {
                    let address =
                        self.scene.buffer_address(region.buffer.buffer)? + region.buffer.offset;
                    built.push(crate::address::DeviceMemoryImageCopy {
                        s_type: crate::address::STRUCTURE_TYPE_DEVICE_MEMORY_IMAGE_COPY,
                        p_next: std::ptr::null(),
                        address_range: crate::address::DeviceAddressRange {
                            address,
                            size: region.size,
                        },
                        address_flags: region.flags,
                        address_row_length: region.buffer_row_length,
                        address_image_height: region.buffer_image_height,
                        image_subresource: vk::ImageSubresourceLayers {
                            aspect_mask: vk::ImageAspectFlags::from_raw(
                                region.image_subresource.aspect,
                            ),
                            mip_level: region.image_subresource.mip_level,
                            base_array_layer: region.image_subresource.base_array_layer,
                            layer_count: region.image_subresource.layer_count,
                        },
                        image_layout: image_layout(region.image_layout),
                        image_offset: vk::Offset3D {
                            x: region.image_offset[0],
                            y: region.image_offset[1],
                            z: region.image_offset[2],
                        },
                        image_extent: vk::Extent3D {
                            width: region.image_extent[0],
                            height: region.image_extent[1],
                            depth: region.image_extent[2],
                        },
                    });
                }
                let info = crate::address::CopyDeviceMemoryImageInfo {
                    s_type: crate::address::STRUCTURE_TYPE_COPY_DEVICE_MEMORY_IMAGE_INFO,
                    p_next: std::ptr::null(),
                    image: handle,
                    region_count: built.len() as u32,
                    p_regions: built.as_ptr(),
                };
                if *to_image {
                    let Some(call) = self.realm().optional.cmd_copy_memory_to_image else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    unsafe { call(buffer, &info) };
                } else {
                    let Some(call) = self.realm().optional.cmd_copy_image_to_memory else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    unsafe { call(buffer, &info) };
                }
            }
            Command::FillMemory {
                destination,
                size,
                data,
                flags,
            } => {
                if *flags != 0 {
                    let Some(call) = self.realm().optional.cmd_fill_memory else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let address =
                        self.scene.buffer_address(destination.buffer)? + destination.offset;
                    let range = crate::address::DeviceAddressRange {
                        address,
                        size: *size,
                    };
                    unsafe { call(buffer, &range, *flags, *data) };
                } else {
                    let handle = self.scene.buffer(destination.buffer)?;
                    unsafe {
                        self.realm().device.cmd_fill_buffer(
                            buffer,
                            handle,
                            destination.offset,
                            *size,
                            *data,
                        )
                    };
                }
            }
            Command::UpdateMemory {
                destination,
                data,
                flags,
            } => {
                let mut patched = data.clone();
                self.patcher
                    .patch_bytes(destination.buffer, destination.offset, &mut patched)?;
                if *flags != 0 {
                    let Some(call) = self.realm().optional.cmd_update_memory else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let size = patched.len() as u64;
                    let range = crate::address::DeviceAddressRange {
                        address: self.scene.buffer_address(destination.buffer)?
                            + destination.offset,
                        size: buffer_range_size(
                            &self.scene,
                            destination.buffer,
                            destination.offset,
                            size,
                        ),
                    };
                    unsafe {
                        call(
                            buffer,
                            &range,
                            *flags,
                            size,
                            patched.as_ptr().cast::<std::ffi::c_void>(),
                        )
                    };
                } else {
                    let handle = self.scene.buffer(destination.buffer)?;
                    unsafe {
                        self.realm().device.cmd_update_buffer(
                            buffer,
                            handle,
                            destination.offset,
                            &patched,
                        )
                    };
                }
            }
            Command::CopyQueryPoolResultsMemory {
                pool,
                first,
                count,
                destination,
                stride,
                flags,
                address_flags,
            } => {
                self.note_query_result_spans(
                    capture,
                    *pool,
                    *count,
                    destination.buffer,
                    destination.offset,
                    *stride,
                    *flags,
                );
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    if *address_flags != 0 {
                        let Some(call) =
                            self.realm().optional.cmd_copy_query_pool_results_to_memory
                        else {
                            return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                        };
                        let range = crate::address::StridedDeviceAddressRange {
                            address: self.scene.buffer_address(destination.buffer)?
                                + destination.offset,
                            size: buffer_range_size(
                                &self.scene,
                                destination.buffer,
                                destination.offset,
                                query_result_transfer_size(capture, *pool, *count, *stride, *flags),
                            ),
                            stride: *stride,
                        };
                        unsafe {
                            call(
                                buffer,
                                handle,
                                *first,
                                *count,
                                &range,
                                *address_flags,
                                vk::QueryResultFlags::from_raw(*flags),
                            )
                        };
                    } else {
                        let target = self.scene.buffer(destination.buffer)?;
                        unsafe {
                            self.realm().device.cmd_copy_query_pool_results(
                                buffer,
                                handle,
                                *first,
                                *count,
                                target,
                                destination.offset,
                                *stride,
                                vk::QueryResultFlags::from_raw(*flags),
                            )
                        };
                    }
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::WriteMemoryMarker {
                stage,
                destination,
                marker,
                flags,
            } => {
                if let Some(call) = self.realm().optional.cmd_write_marker_to_memory {
                    let address =
                        self.scene.buffer_address(destination.buffer)? + destination.offset;
                    let info = crate::address::MemoryMarkerInfoAmd {
                        s_type: crate::address::STRUCTURE_TYPE_MEMORY_MARKER_INFO_AMD,
                        p_next: std::ptr::null(),
                        stage: vk::PipelineStageFlags2::from_raw(*stage),
                        dst_range: crate::address::DeviceAddressRange { address, size: 4 },
                        dst_flags: *flags,
                        marker: *marker,
                    };
                    unsafe { call(buffer, &info) };
                } else {
                    if *flags != 0 {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    }
                    let Some(call) = self.realm().optional.write_buffer_marker else {
                        return Err(Error::UnsupportedCommand("memory marker"));
                    };
                    let stage = u32::try_from(*stage)
                        .map_err(|_| Error::UnsupportedCommand("memory marker stage"))?;
                    let handle = self.scene.buffer(destination.buffer)?;
                    unsafe {
                        call(
                            buffer,
                            vk::PipelineStageFlags::from_raw(stage),
                            handle,
                            destination.offset,
                            *marker,
                        )
                    };
                }
            }
            Command::DrawIndirectCount {
                buffer: args,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                indexed,
                address_flags,
                count_address_flags,
            } => {
                if *address_flags != 0
                    || *count_address_flags != 0
                    || u32::try_from(*stride).is_err()
                {
                    let call = match *indexed {
                        true => self.realm().optional.cmd_draw_indexed_indirect_count2,
                        false => self.realm().optional.cmd_draw_indirect_count2,
                    };
                    let Some(call) = call else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let element_bytes = if *indexed { 20 } else { 16 };
                    let info = crate::address::DrawIndirectCount2Info {
                        s_type: crate::address::STRUCTURE_TYPE_DRAW_INDIRECT_COUNT_2_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::StridedDeviceAddressRange {
                            address: self.scene.buffer_address(*args)? + *offset,
                            size: buffer_range_size(
                                &self.scene,
                                *args,
                                *offset,
                                strided_command_span(*max_draw_count, *stride, element_bytes),
                            ),
                            stride: *stride,
                        },
                        address_flags: *address_flags,
                        count_address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*count_buffer)? + *count_offset,
                            size: buffer_range_size(&self.scene, *count_buffer, *count_offset, 4),
                        },
                        count_address_flags: *count_address_flags,
                        max_draw_count: *max_draw_count,
                    };
                    unsafe { call(buffer, &info) };
                } else {
                    let args = self.scene.buffer(*args)?;
                    let count = self.scene.buffer(*count_buffer)?;
                    let stride = legacy_stride(*stride)?;
                    if *indexed {
                        unsafe {
                            self.realm().device.cmd_draw_indexed_indirect_count(
                                buffer,
                                args,
                                *offset,
                                count,
                                *count_offset,
                                *max_draw_count,
                                stride,
                            )
                        };
                    } else {
                        unsafe {
                            self.realm().device.cmd_draw_indirect_count(
                                buffer,
                                args,
                                *offset,
                                count,
                                *count_offset,
                                *max_draw_count,
                                stride,
                            )
                        };
                    }
                }
            }
            Command::Dispatch { x, y, z } => unsafe {
                self.realm().device.cmd_dispatch(buffer, *x, *y, *z)
            },
            Command::DispatchIndirect {
                buffer: args,
                offset,
                address_flags,
            } => {
                if *address_flags != 0 {
                    let Some(call) = self.realm().optional.cmd_dispatch_indirect2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let info = crate::address::DispatchIndirect2Info {
                        s_type: crate::address::STRUCTURE_TYPE_DISPATCH_INDIRECT_2_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*args)? + *offset,
                            size: buffer_range_size(&self.scene, *args, *offset, 12),
                        },
                        address_flags: *address_flags,
                    };
                    unsafe { call(buffer, &info) };
                } else {
                    let handle = self.scene.buffer(*args)?;
                    unsafe {
                        self.realm()
                            .device
                            .cmd_dispatch_indirect(buffer, handle, *offset)
                    };
                }
            }
            Command::CopyBuffer {
                source,
                destination,
                regions,
            } => {
                for region in regions {
                    if region.size > 0 {
                        self.nondeterministic_copies.push(NondeterministicCopy {
                            source: *source,
                            source_offset: region.source_offset,
                            destination: *destination,
                            destination_offset: region.destination_offset,
                            size: region.size,
                        });
                    }
                }
                let source = self.scene.buffer(*source)?;
                let destination = self.scene.buffer(*destination)?;
                let regions: Vec<vk::BufferCopy> = regions
                    .iter()
                    .map(|region| {
                        vk::BufferCopy::default()
                            .src_offset(region.source_offset)
                            .dst_offset(region.destination_offset)
                            .size(region.size)
                    })
                    .collect();
                unsafe {
                    self.realm()
                        .device
                        .cmd_copy_buffer(buffer, source, destination, &regions)
                };
            }
            Command::InitializeGraphScratchMemory {
                pipeline,
                scratch,
                scratch_size,
            } => {
                let Some(call) = self
                    .realm()
                    .optional
                    .cmd_initialize_graph_scratch_memory_amdx
                else {
                    return Err(Error::MissingExtension("VK_AMDX_shader_enqueue"));
                };
                let handle = self.scene.pipeline(*pipeline)?;
                let address = self.scene.buffer_address(scratch.buffer)? + scratch.offset;
                unsafe { call(buffer, handle, address, *scratch_size) };
            }
            Command::DispatchGraph {
                scratch,
                scratch_size,
                infos,
            } => {
                let Some(call) = self.realm().optional.cmd_dispatch_graph_amdx else {
                    return Err(Error::MissingExtension("VK_AMDX_shader_enqueue"));
                };
                let bind_point =
                    godray_model::vulkan::execution_graph::PIPELINE_BIND_POINT_EXECUTION_GRAPH_AMDX;
                let bound = *self
                    .bound_pipelines
                    .get(&(buffer, bind_point))
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(
                            "vkCmdDispatchGraphAMDX ran without a bound execution graph pipeline"
                                .to_owned(),
                        )
                    })?;
                let mut payload_buffers: Vec<Vec<u8>> = Vec::with_capacity(infos.len());
                let mut raw_infos = Vec::with_capacity(infos.len());
                for info in infos {
                    let node_index = self
                        .scene
                        .execution_graph_node(bound, info.node_index)
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(format!(
                                "vkCmdDispatchGraphAMDX dispatched captured node index {}, which the captured pipeline never queried for a node index",
                                info.node_index
                            ))
                        })?;
                    let mut flat = Vec::new();
                    if !info.payloads.is_empty() && info.payload_stride == 0 {
                        return Err(Error::UnsupportedCapture(
                            "a captured graph dispatch carries payloads with a zero payload stride"
                                .to_owned(),
                        ));
                    }
                    for payload in &info.payloads {
                        if payload.len() as u64 != info.payload_stride {
                            return Err(Error::UnsupportedCapture(
                                "a captured graph dispatch payload does not match its payload stride"
                                    .to_owned(),
                            ));
                        }
                        flat.extend_from_slice(payload);
                    }
                    self.patcher
                        .relocate_addresses(&mut flat, 0, self.recording_realm)?;
                    let payload_count = u32::try_from(info.payloads.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "a graph dispatch carries more payloads than the API can express"
                                .to_owned(),
                        )
                    })?;
                    payload_buffers.push(flat);
                    let payloads = if payload_count == 0 {
                        0
                    } else {
                        payload_buffers
                            .last()
                            .map_or(0, |buffer| buffer.as_ptr() as usize as u64)
                    };
                    raw_infos.push(
                        godray_model::vulkan::execution_graph::DispatchGraphInfoAmdx {
                            node_index,
                            payload_count,
                            payloads,
                            payload_stride: info.payload_stride,
                        },
                    );
                }
                let count_info =
                    godray_model::vulkan::execution_graph::DispatchGraphCountInfoAmdx {
                        count: u32::try_from(raw_infos.len()).map_err(|_| {
                            Error::UnsupportedCapture(
                                "a graph dispatch carries more infos than the API can express"
                                    .to_owned(),
                            )
                        })?,
                        infos: if raw_infos.is_empty() {
                            0
                        } else {
                            raw_infos.as_ptr() as usize as u64
                        },
                        stride: std::mem::size_of::<
                            godray_model::vulkan::execution_graph::DispatchGraphInfoAmdx,
                        >() as u64,
                    };
                let address = self.scene.buffer_address(scratch.buffer)? + scratch.offset;
                unsafe { call(buffer, address, *scratch_size, &count_info) };
            }
            Command::DispatchGraphIndirect {
                scratch,
                scratch_size,
                count,
                infos,
                stride,
            } => {
                let Some(call) = self.realm().optional.cmd_dispatch_graph_indirect_amdx else {
                    return Err(Error::MissingExtension("VK_AMDX_shader_enqueue"));
                };
                if *count > 0 && *stride < 24 {
                    return Err(Error::UnsupportedCapture(
                        "vkCmdDispatchGraphIndirectAMDX dispatched infos with a stride smaller than its dispatch info structure"
                            .to_owned(),
                    ));
                }
                let address = self.scene.buffer_address(scratch.buffer)? + scratch.offset;
                let infos_address = if infos.buffer.is_none() {
                    if *count != 0 {
                        return Err(Error::UnsupportedCapture(
                            "vkCmdDispatchGraphIndirectAMDX dispatched infos without a captured buffer"
                                .to_owned(),
                        ));
                    }
                    0
                } else {
                    self.scene.buffer_address(infos.buffer)? + infos.offset
                };
                let count_info =
                    godray_model::vulkan::execution_graph::DispatchGraphCountInfoAmdx {
                        count: *count,
                        infos: infos_address,
                        stride: *stride,
                    };
                unsafe { call(buffer, address, *scratch_size, &count_info) };
            }
            Command::DispatchGraphIndirectCount {
                scratch,
                scratch_size,
                count_info,
            } => {
                let Some(call) = self.realm().optional.cmd_dispatch_graph_indirect_count_amdx
                else {
                    return Err(Error::MissingExtension("VK_AMDX_shader_enqueue"));
                };
                let address = self.scene.buffer_address(scratch.buffer)? + scratch.offset;
                let count_info_address =
                    self.scene.buffer_address(count_info.buffer)? + count_info.offset;
                unsafe { call(buffer, address, *scratch_size, count_info_address) };
            }
            Command::DataGraphDispatch {
                session,
                flags,
                optical_flow,
            } => {
                let Some(call) = self.realm().optional.cmd_dispatch_data_graph_arm else {
                    return Err(Error::MissingExtension("VK_ARM_data_graph"));
                };
                let session = self.scene.data_graph_session(*session)?;
                let mut optical_flow = optical_flow.map(|flow| {
                    godray_model::vulkan::data_graph::DataGraphPipelineOpticalFlowDispatchInfoArm {
                        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_OPTICAL_FLOW_DISPATCH_INFO_ARM,
                        p_next: std::ptr::null_mut(),
                        flags: flow.flags,
                        mean_flow_l1_norm_hint: flow.mean_flow_l1_norm_hint,
                    }
                });
                let info =
                    godray_model::vulkan::data_graph::DataGraphPipelineDispatchInfoArm {
                        s_type: godray_model::vulkan::data_graph::STRUCTURE_TYPE_DATA_GRAPH_PIPELINE_DISPATCH_INFO_ARM,
                        p_next: optical_flow
                            .as_mut()
                            .map_or(std::ptr::null_mut(), |flow| {
                                std::ptr::from_mut(flow).cast::<std::ffi::c_void>()
                            }),
                        flags: *flags,
                    };
                unsafe { call(buffer, session, &info) };
            }
            Command::CopyTensor {
                source,
                destination,
                regions,
            } => {
                let Some(copy) = self.realm().optional.cmd_copy_tensor_arm else {
                    return Err(Error::MissingExtension("VK_ARM_tensors"));
                };
                let source = self.scene.tensor(*source)?;
                let destination = self.scene.tensor(*destination)?;
                let raw = regions
                    .iter()
                    .map(|region| {
                        let dimensions = region.extent.len();
                        if region.source_offset.len() != dimensions
                            || region.destination_offset.len() != dimensions
                        {
                            return Err(Error::UnsupportedCapture(
                                "a tensor copy region carries offsets and extents of different dimensions"
                                    .to_owned(),
                            ));
                        }
                        Ok(godray_model::vulkan::tensor::TensorCopyArm {
                            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_COPY_ARM,
                            p_next: std::ptr::null(),
                            dimension_count: u32::try_from(dimensions).map_err(|_| {
                                Error::UnsupportedCapture(
                                    "a tensor copy region carries more dimensions than replay can express"
                                        .to_owned(),
                                )
                            })?,
                            p_src_offset: if region.source_offset.is_empty() {
                                std::ptr::null()
                            } else {
                                region.source_offset.as_ptr()
                            },
                            p_dst_offset: if region.destination_offset.is_empty() {
                                std::ptr::null()
                            } else {
                                region.destination_offset.as_ptr()
                            },
                            p_extent: if region.extent.is_empty() {
                                std::ptr::null()
                            } else {
                                region.extent.as_ptr()
                            },
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                let info = godray_model::vulkan::tensor::CopyTensorInfoArm {
                    s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_COPY_TENSOR_INFO_ARM,
                    p_next: std::ptr::null(),
                    src_tensor: source,
                    dst_tensor: destination,
                    region_count: u32::try_from(raw.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "a tensor copy carries more regions than replay can express".to_owned(),
                        )
                    })?,
                    p_regions: if raw.is_empty() {
                        std::ptr::null()
                    } else {
                        raw.as_ptr()
                    },
                };
                unsafe { copy(buffer, &info) };
            }
            Command::CopyBufferImage {
                buffer: source,
                image,
                layout,
                to_image,
                regions,
            } => {
                let source = self.scene.buffer(*source)?;
                let image_id = *image;
                let image = self.scene.image(image_id)?;
                for region in regions {
                    self.ensure_image_layout(
                        buffer,
                        image_id,
                        &Self::subresource_layout_range(&region.image_subresource),
                        *layout,
                    )?;
                }
                let regions: Vec<vk::BufferImageCopy> =
                    regions.iter().map(buffer_image_copy).collect();
                if *to_image {
                    unsafe {
                        self.realm().device.cmd_copy_buffer_to_image(
                            buffer,
                            source,
                            image,
                            image_layout(*layout),
                            &regions,
                        )
                    };
                } else {
                    unsafe {
                        self.realm().device.cmd_copy_image_to_buffer(
                            buffer,
                            image,
                            image_layout(*layout),
                            source,
                            &regions,
                        )
                    };
                }
            }
            Command::CopyImage {
                source,
                destination,
                source_layout,
                destination_layout,
                regions,
            } => {
                let source_id = *source;
                let destination_id = *destination;
                let source = self.scene.image(source_id)?;
                let destination = self.scene.image(destination_id)?;
                for region in regions {
                    self.ensure_image_layout(
                        buffer,
                        source_id,
                        &Self::subresource_layout_range(&region.source_subresource),
                        *source_layout,
                    )?;
                    self.ensure_image_layout(
                        buffer,
                        destination_id,
                        &Self::subresource_layout_range(&region.destination_subresource),
                        *destination_layout,
                    )?;
                }
                let regions: Vec<vk::ImageCopy> = regions.iter().map(image_copy).collect();
                unsafe {
                    self.realm().device.cmd_copy_image(
                        buffer,
                        source,
                        image_layout(*source_layout),
                        destination,
                        image_layout(*destination_layout),
                        &regions,
                    )
                };
            }
            Command::BlitImage {
                source,
                destination,
                source_layout,
                destination_layout,
                filter,
                regions,
            } => {
                let source_id = *source;
                let destination_id = *destination;
                let source = self.scene.image(source_id)?;
                let destination = self.scene.image(destination_id)?;
                for region in regions {
                    self.ensure_image_layout(
                        buffer,
                        source_id,
                        &Self::subresource_layout_range(&region.source_subresource),
                        *source_layout,
                    )?;
                    self.ensure_image_layout(
                        buffer,
                        destination_id,
                        &Self::subresource_layout_range(&region.destination_subresource),
                        *destination_layout,
                    )?;
                }
                let regions: Vec<vk::ImageBlit> = regions.iter().map(image_blit).collect();
                unsafe {
                    self.realm().device.cmd_blit_image(
                        buffer,
                        source,
                        image_layout(*source_layout),
                        destination,
                        image_layout(*destination_layout),
                        &regions,
                        vk::Filter::from_raw(*filter as i32),
                    )
                };
            }
            Command::ResolveImage {
                source,
                destination,
                source_layout,
                destination_layout,
                resolve2,
                mode,
                regions,
            } => {
                let source_id = *source;
                let destination_id = *destination;
                let source = self.scene.image(source_id)?;
                let destination = self.scene.image(destination_id)?;
                for region in regions {
                    self.ensure_image_layout(
                        buffer,
                        source_id,
                        &Self::subresource_layout_range(&region.source_subresource),
                        *source_layout,
                    )?;
                    self.ensure_image_layout(
                        buffer,
                        destination_id,
                        &Self::subresource_layout_range(&region.destination_subresource),
                        *destination_layout,
                    )?;
                }
                let mut mode_info = ResolveImageModeInfo {
                    s_type: 1_000_630_004,
                    p_next: std::ptr::null(),
                    flags: mode.map_or(0, |mode| mode.flags),
                    resolve: mode.map_or(0, |mode| mode.resolve as i32),
                    stencil: mode.map_or(0, |mode| mode.stencil as i32),
                };
                if *resolve2 || mode.is_some() {
                    let Some(resolve) = self.realm().optional.cmd_resolve_image2 else {
                        return Err(Error::UnsupportedCommand("resolve image 2"));
                    };
                    let regions: Vec<vk::ImageResolve2> =
                        regions.iter().map(image_resolve_two).collect();
                    let mut info = vk::ResolveImageInfo2::default()
                        .src_image(source)
                        .src_image_layout(image_layout(*source_layout))
                        .dst_image(destination)
                        .dst_image_layout(image_layout(*destination_layout))
                        .regions(&regions);
                    if mode.is_some() {
                        info.p_next = (&mode_info as *const ResolveImageModeInfo).cast();
                    }
                    let _ = &mut mode_info;
                    unsafe { resolve(buffer, &info) };
                } else {
                    let regions: Vec<vk::ImageResolve> =
                        regions.iter().map(image_resolve).collect();
                    unsafe {
                        self.realm().device.cmd_resolve_image(
                            buffer,
                            source,
                            image_layout(*source_layout),
                            destination,
                            image_layout(*destination_layout),
                            &regions,
                        )
                    };
                }
            }
            Command::ClearColorImage {
                image,
                layout,
                value,
                ranges,
            } => {
                let handle = self.scene.image(*image)?;
                for range in ranges {
                    self.ensure_image_layout(buffer, *image, range, *layout)?;
                }
                let ranges: Vec<vk::ImageSubresourceRange> =
                    ranges.iter().map(subresource_range).collect();
                let clear = raw_clear(*value);
                unsafe {
                    self.realm().device.cmd_clear_color_image(
                        buffer,
                        handle,
                        image_layout(*layout),
                        &clear.color,
                        &ranges,
                    )
                };
            }
            Command::ClearDepthStencilImage {
                image,
                layout,
                depth,
                stencil,
                ranges,
            } => {
                let handle = self.scene.image(*image)?;
                for range in ranges {
                    self.ensure_image_layout(buffer, *image, range, *layout)?;
                }
                let ranges: Vec<vk::ImageSubresourceRange> =
                    ranges.iter().map(subresource_range).collect();
                let value = vk::ClearDepthStencilValue {
                    depth: *depth,
                    stencil: *stencil,
                };
                unsafe {
                    self.realm().device.cmd_clear_depth_stencil_image(
                        buffer,
                        handle,
                        image_layout(*layout),
                        &value,
                        &ranges,
                    )
                };
            }
            Command::FillBuffer {
                buffer: target,
                offset,
                size,
                data,
            } => {
                let handle = self.scene.buffer(*target)?;
                unsafe {
                    self.realm()
                        .device
                        .cmd_fill_buffer(buffer, handle, *offset, *size, *data)
                };
            }
            Command::UpdateBuffer {
                buffer: target,
                offset,
                data,
            } => {
                let handle = self.scene.buffer(*target)?;
                let mut patched = data.clone();
                self.patcher.patch_bytes(*target, *offset, &mut patched)?;
                unsafe {
                    self.realm()
                        .device
                        .cmd_update_buffer(buffer, handle, *offset, &patched)
                };
            }
            Command::Barrier {
                dependency_flags,
                memory_barriers,
                buffer_barriers,
                image_barriers,
                tensor_barriers,
                sync2,
            } => {
                self.record_barrier(
                    buffer,
                    *dependency_flags,
                    memory_barriers,
                    buffer_barriers,
                    image_barriers,
                    tensor_barriers,
                    *sync2,
                )?;
                if crate::scan::orders_builds(memory_barriers, buffer_barriers, image_barriers) {
                    let mark = self.scratch_mark;
                    self.scene.scratch_rewind(self.recording_realm, mark);
                }
            }
            Command::MarkerBegin { .. } | Command::MarkerEnd | Command::InsertLabel { .. } => {}
            Command::ExecuteCommands { command_buffers } => {
                let mut children = Vec::with_capacity(command_buffers.len());
                for child in command_buffers {
                    if !capture.recordings.contains_key(&child.recording) {
                        self.warnings.push(format!(
                            "recording {} executes sub-recording {} which the capture does not contain",
                            recording, child.recording
                        ));
                        continue;
                    }
                    children.push(self.record_secondary(
                        capture,
                        child.recording,
                        visited,
                        passes,
                        family,
                    )?);
                }
                if !children.is_empty() {
                    unsafe {
                        self.realm().device.cmd_execute_commands(buffer, &children);
                    }
                }
            }
            Command::SetDynamic(state) => {
                self.record_dynamic(buffer, state.clone(), ordinal)?;
            }
            Command::BindShadingRateImage { view, layout } => {
                let Some(bind) = self.realm().optional.bind_shading_rate_image else {
                    return Err(Error::MissingExtension(
                        "VK_NV_shading_rate_image, which the capture binds a shading rate image with",
                    ));
                };
                let handle = self.scene.view(*view)?;
                let layout = crate::context::image_layout(*layout);
                unsafe { bind(buffer, handle, layout) };
            }
            Command::ClearAttachments { attachments, rects } => {
                let attachments: Vec<vk::ClearAttachment> = attachments
                    .iter()
                    .map(|attachment| {
                        vk::ClearAttachment::default()
                            .aspect_mask(vk::ImageAspectFlags::from_raw(attachment.aspect))
                            .color_attachment(attachment.color_attachment)
                            .clear_value(raw_clear(attachment.value))
                    })
                    .collect();
                let rects: Vec<vk::ClearRect> = rects
                    .iter()
                    .map(|rect| vk::ClearRect {
                        rect: self::rect(&rect.rect),
                        base_array_layer: rect.base_array_layer,
                        layer_count: rect.layer_count,
                    })
                    .collect();
                unsafe {
                    self.realm()
                        .device
                        .cmd_clear_attachments(buffer, &attachments, &rects)
                };
            }
            Command::DrawMeshTasks {
                group_count_x,
                group_count_y,
                group_count_z,
            } => match self.realm().optional.draw_mesh_tasks {
                Some(draw) => unsafe {
                    draw(buffer, *group_count_x, *group_count_y, *group_count_z)
                },
                None => {
                    return Err(Error::UnsupportedCommand(
                        "mesh shader draw without VK_EXT_mesh_shader",
                    ));
                }
            },
            Command::DrawMeshTasksNv {
                task_count,
                first_task,
            } => match self.realm().optional.draw_mesh_tasks_nv {
                Some(draw) => unsafe { draw(buffer, *task_count, *first_task) },
                None => {
                    return Err(Error::UnsupportedCommand(
                        "mesh shader draw without VK_NV_mesh_shader",
                    ));
                }
            },
            Command::DrawMeshTasksIndirect {
                buffer: indirect,
                offset,
                draw_count,
                stride,
                address_flags,
            } => {
                if *address_flags != 0 || u32::try_from(*stride).is_err() {
                    let Some(draw) = self.realm().optional.cmd_draw_mesh_tasks_indirect2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let info = crate::address::DrawIndirect2Info {
                        s_type: crate::address::STRUCTURE_TYPE_DRAW_INDIRECT_2_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::StridedDeviceAddressRange {
                            address: self.scene.buffer_address(*indirect)? + *offset,
                            size: buffer_range_size(
                                &self.scene,
                                *indirect,
                                *offset,
                                strided_command_span(*draw_count, *stride, 12),
                            ),
                            stride: *stride,
                        },
                        address_flags: *address_flags,
                        draw_count: *draw_count,
                    };
                    unsafe { draw(buffer, &info) };
                } else {
                    let Some(draw) = self.realm().optional.draw_mesh_tasks_indirect else {
                        return Err(Error::UnsupportedCommand(
                            "mesh shader indirect draw without VK_EXT_mesh_shader",
                        ));
                    };
                    let handle = self.scene.buffer(*indirect)?;
                    let stride = legacy_stride(*stride)?;
                    unsafe { draw(buffer, handle, *offset, *draw_count, stride) };
                }
            }
            Command::DrawMeshTasksIndirectCount {
                buffer: indirect,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                address_flags,
                count_address_flags,
            } => {
                if *address_flags != 0
                    || *count_address_flags != 0
                    || u32::try_from(*stride).is_err()
                {
                    let Some(draw) = self.realm().optional.cmd_draw_mesh_tasks_indirect_count2
                    else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let info = crate::address::DrawIndirectCount2Info {
                        s_type: crate::address::STRUCTURE_TYPE_DRAW_INDIRECT_COUNT_2_INFO_KHR,
                        p_next: std::ptr::null(),
                        address_range: crate::address::StridedDeviceAddressRange {
                            address: self.scene.buffer_address(*indirect)? + *offset,
                            size: buffer_range_size(
                                &self.scene,
                                *indirect,
                                *offset,
                                strided_command_span(*max_draw_count, *stride, 12),
                            ),
                            stride: *stride,
                        },
                        address_flags: *address_flags,
                        count_address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*count_buffer)? + *count_offset,
                            size: buffer_range_size(&self.scene, *count_buffer, *count_offset, 4),
                        },
                        count_address_flags: *count_address_flags,
                        max_draw_count: *max_draw_count,
                    };
                    unsafe { draw(buffer, &info) };
                } else {
                    let Some(draw) = self.realm().optional.draw_mesh_tasks_indirect_count else {
                        return Err(Error::UnsupportedCommand(
                            "mesh shader indirect count draw without VK_EXT_mesh_shader",
                        ));
                    };
                    let handle = self.scene.buffer(*indirect)?;
                    let count = self.scene.buffer(*count_buffer)?;
                    let stride = legacy_stride(*stride)?;
                    unsafe {
                        draw(
                            buffer,
                            handle,
                            *offset,
                            count,
                            *count_offset,
                            *max_draw_count,
                            stride,
                        );
                    }
                }
            }
            Command::DispatchBase {
                base_x,
                base_y,
                base_z,
                group_count_x,
                group_count_y,
                group_count_z,
            } => unsafe {
                self.realm().device.cmd_dispatch_base(
                    buffer,
                    *base_x,
                    *base_y,
                    *base_z,
                    *group_count_x,
                    *group_count_y,
                    *group_count_z,
                )
            },
            Command::TraceRays {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            } => {
                let [raygen, miss, hit, callable] =
                    self.trace_regions(raygen, miss, hit, callable)?;
                if let Some(pipeline) = self.bound_pipelines.get(&(
                    buffer,
                    vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32,
                )) && !self.scene.ray_tracing_handles.contains_key(pipeline)
                {
                    return Err(Error::MissingShaderGroupHandles(*pipeline));
                }
                unsafe {
                    self.realm().ray_tracing.cmd_trace_rays(
                        buffer, &raygen, &miss, &hit, &callable, *width, *height, *depth,
                    )
                };
            }
            Command::TraceRaysNv {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            } => {
                let regions = self.nv_trace_regions(&[*raygen, *miss, *hit, *callable])?;
                if let Some(pipeline) = self.bound_pipelines.get(&(
                    buffer,
                    vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32,
                )) && !self.scene.ray_tracing_handles.contains_key(pipeline)
                {
                    return Err(Error::MissingShaderGroupHandles(*pipeline));
                }
                unsafe {
                    self.realm().nv_ray_tracing.cmd_trace_rays(
                        buffer,
                        regions[0].buffer,
                        regions[0].offset,
                        regions[1].buffer,
                        regions[1].offset,
                        regions[1].stride,
                        regions[2].buffer,
                        regions[2].offset,
                        regions[2].stride,
                        regions[3].buffer,
                        regions[3].offset,
                        regions[3].stride,
                        *width,
                        *height,
                        *depth,
                    )
                };
            }
            Command::TraceRaysIndirect {
                raygen,
                miss,
                hit,
                callable,
                dispatch,
            } => {
                let [raygen, miss, hit, callable] =
                    self.trace_regions(raygen, miss, hit, callable)?;
                if let Some(pipeline) = self.bound_pipelines.get(&(
                    buffer,
                    vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32,
                )) && !self.scene.ray_tracing_handles.contains_key(pipeline)
                {
                    return Err(Error::MissingShaderGroupHandles(*pipeline));
                }
                let address = self.scene.buffer_address(dispatch.buffer)? + dispatch.offset;
                unsafe {
                    self.realm()
                        .ray_tracing
                        .cmd_trace_rays_indirect(buffer, &raygen, &miss, &hit, &callable, address)
                };
            }
            Command::TraceRaysIndirect2 { dispatch } => {
                if let Some(pipeline) = self.bound_pipelines.get(&(
                    buffer,
                    vk::PipelineBindPoint::RAY_TRACING_KHR.as_raw() as u32,
                )) && !self.scene.ray_tracing_handles.contains_key(pipeline)
                {
                    return Err(Error::MissingShaderGroupHandles(*pipeline));
                }
                let trace = self
                    .realm()
                    .optional
                    .cmd_trace_rays_indirect2
                    .ok_or(Error::MissingExtension("VK_KHR_ray_tracing_maintenance1"))?;
                let address = self.trace_indirect2_address(*dispatch)?;
                unsafe { trace(buffer, address) };
            }
            Command::BuildAccelerationStructures { builds } => {
                for build in builds {
                    self.build_acceleration_structure(buffer, capture, build)?;
                }
            }
            Command::BuildClusterAccelerationStructure { build } => {
                self.build_cluster_acceleration_structure(buffer, build)?;
            }
            Command::BuildPartitionedAccelerationStructures { build } => {
                self.build_partitioned_acceleration_structures(buffer, build)?;
            }
            Command::SetRayTracingPipelineStackSize { size } => {
                let Some(set) = self.realm().optional.set_ray_tracing_pipeline_stack_size else {
                    return Err(Error::UnsupportedCommand("ray tracing pipeline stack size"));
                };
                unsafe { set(buffer, *size) };
            }
            Command::UpdatePipelineIndirectBuffer { pipeline } => {
                let Some(update) = self.realm().optional.cmd_update_pipeline_indirect_buffer_nv
                else {
                    return Err(Error::MissingExtension(
                        "VK_NV_device_generated_commands_compute",
                    ));
                };
                let handle = self.scene.pipeline(*pipeline)?;
                unsafe { update(buffer, vk::PipelineBindPoint::COMPUTE, handle) };
                let Some(Object::ComputePipeline(model)) =
                    capture.objects.get(*pipeline).map(|entry| &entry.object)
                else {
                    return Err(Error::MissingObject(pipeline.raw()));
                };
                let Some(indirect) = model.indirect else {
                    return Err(Error::UnsupportedCapture(format!(
                        "pipeline #{pipeline} was updated as an indirect pipeline without a captured indirect buffer"
                    )));
                };
                self.nondeterministic
                    .entry(indirect.buffer)
                    .or_default()
                    .push(crate::patch::Span {
                        offset: indirect.offset,
                        width: indirect.size,
                    });
            }
            Command::WriteAccelerationStructuresProperties {
                structures,
                query_type,
                pool,
                first,
            } => {
                let nv_structures = structures
                    .iter()
                    .filter(|structure| {
                        self.scene
                            .acceleration_structure(**structure)
                            .is_ok_and(|resources| {
                                resources.nv_handle != vk::AccelerationStructureNV::null()
                            })
                    })
                    .count();
                if nv_structures > 0 && nv_structures != structures.len() {
                    return Err(Error::UnsupportedCapture(
                        "an acceleration structure property query mixes VK_NV_ray_tracing and VK_KHR_acceleration_structure objects"
                            .to_owned(),
                    ));
                }
                if nv_structures > 0 {
                    if let Some(query_pool) = self.scene.query_pool(*pool)? {
                        let handles = structures
                            .iter()
                            .map(|structure| self.scene.acceleration_structure_nv(*structure))
                            .collect::<Result<Vec<_>, _>>()?;
                        unsafe {
                            self.realm()
                                .nv_ray_tracing
                                .cmd_write_acceleration_structures_properties(
                                    buffer,
                                    &handles,
                                    vk::QueryType::from_raw(*query_type as i32),
                                    query_pool,
                                    *first,
                                )
                        };
                    } else {
                        self.skipped_query_commands += 1;
                    }
                } else {
                    let Some(write) = self
                        .realm()
                        .optional
                        .write_acceleration_structures_properties
                    else {
                        return Err(Error::UnsupportedCommand(
                            "acceleration structure property query",
                        ));
                    };
                    if let Some(query_pool) = self.scene.query_pool(*pool)? {
                        let handles = structures
                            .iter()
                            .map(|structure| self.scene.acceleration_structure(*structure))
                            .collect::<Result<Vec<_>, _>>()?
                            .into_iter()
                            .map(|structure| structure.handle)
                            .collect::<Vec<_>>();
                        unsafe {
                            write(
                                buffer,
                                handles.len() as u32,
                                handles.as_ptr(),
                                vk::QueryType::from_raw(*query_type as i32),
                                query_pool,
                                *first,
                            )
                        };
                    } else {
                        self.skipped_query_commands += 1;
                    }
                }
            }
            Command::CopyAccelerationStructure {
                source,
                destination,
                mode,
            } => {
                let source_nv = self
                    .scene
                    .acceleration_structure(*source)
                    .is_ok_and(|resources| {
                        resources.nv_handle != vk::AccelerationStructureNV::null()
                    });
                let destination_nv =
                    self.scene
                        .acceleration_structure(*destination)
                        .is_ok_and(|resources| {
                            resources.nv_handle != vk::AccelerationStructureNV::null()
                        });
                if source_nv || destination_nv {
                    if !source_nv || !destination_nv {
                        return Err(Error::UnsupportedCapture(
                            "acceleration structure copy mixes VK_NV_ray_tracing and VK_KHR_acceleration_structure objects"
                                .to_owned(),
                        ));
                    }
                    let source = self.scene.acceleration_structure_nv(*source)?;
                    let destination = self.scene.acceleration_structure_nv(*destination)?;
                    unsafe {
                        self.realm().nv_ray_tracing.cmd_copy_acceleration_structure(
                            buffer,
                            destination,
                            source,
                            vk::CopyAccelerationStructureModeKHR::from_raw(*mode as i32),
                        )
                    };
                } else {
                    if *mode == vk::CopyAccelerationStructureModeKHR::COMPACT.as_raw() as u32 {
                        return self.record_compaction(buffer, capture, *source, *destination);
                    }
                    if *mode != vk::CopyAccelerationStructureModeKHR::CLONE.as_raw() as u32 {
                        return Err(Error::UnsupportedCommand(
                            "acceleration structure serialization copy",
                        ));
                    }
                    let source = self.scene.acceleration_structure(*source)?.handle;
                    let destination = self.scene.acceleration_structure(*destination)?.handle;
                    let info = vk::CopyAccelerationStructureInfoKHR::default()
                        .src(source)
                        .dst(destination)
                        .mode(vk::CopyAccelerationStructureModeKHR::CLONE);
                    unsafe {
                        self.realm()
                            .acceleration
                            .cmd_copy_acceleration_structure(buffer, &info)
                    };
                }
            }
            Command::CopyAccelerationStructureToMemory {
                source,
                destination,
                mode,
            } => {
                let resources = self.scene.acceleration_structure(*source)?;
                let source = resources.handle;
                let size = resources.size.max(1);
                let info = vk::CopyAccelerationStructureToMemoryInfoKHR::default()
                    .src(source)
                    .dst(vk::DeviceOrHostAddressKHR {
                        device_address: self.scene.slice_address(destination)?,
                    })
                    .mode(vk::CopyAccelerationStructureModeKHR::from_raw(*mode as i32));
                unsafe {
                    self.realm()
                        .acceleration
                        .cmd_copy_acceleration_structure_to_memory(buffer, &info)
                };
                if !destination.buffer.is_none() {
                    let allocation = self
                        .scene
                        .buffer_sizes
                        .get(&destination.buffer)
                        .copied()
                        .unwrap_or(size);
                    self.nondeterministic
                        .entry(destination.buffer)
                        .or_default()
                        .push(crate::patch::Span {
                            offset: destination.offset,
                            width: allocation.saturating_sub(destination.offset).max(1),
                        });
                }
            }
            Command::CopyMemoryToAccelerationStructure {
                source,
                destination,
                mode,
            } => {
                let destination = self.scene.acceleration_structure(*destination)?.handle;
                let info = vk::CopyMemoryToAccelerationStructureInfoKHR::default()
                    .src(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.scene.slice_address(source)?,
                    })
                    .dst(destination)
                    .mode(vk::CopyAccelerationStructureModeKHR::from_raw(*mode as i32));
                unsafe {
                    self.realm()
                        .acceleration
                        .cmd_copy_memory_to_acceleration_structure(buffer, &info)
                };
            }
            Command::BuildMicromaps { builds } => {
                for build in builds {
                    self.build_micromap(buffer, build)?;
                }
            }
            Command::CopyMicromap {
                source,
                destination,
                mode,
            } => {
                let Some(copy) = self.realm().optional.cmd_copy_micromap else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_opacity_micromap, which the capture copies a micromap with",
                    ));
                };
                let info = vk::CopyMicromapInfoEXT::default()
                    .src(self.scene.micromap(*source)?.handle)
                    .dst(self.scene.micromap(*destination)?.handle)
                    .mode(vk::CopyMicromapModeEXT::from_raw(*mode as i32));
                unsafe { copy(buffer, &info) };
            }
            Command::CopyMicromapToMemory {
                source,
                destination,
                mode,
            } => {
                let Some(copy) = self.realm().optional.cmd_copy_micromap_to_memory else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_opacity_micromap, which the capture serializes a micromap with",
                    ));
                };
                let info = vk::CopyMicromapToMemoryInfoEXT::default()
                    .src(self.scene.micromap(*source)?.handle)
                    .dst(vk::DeviceOrHostAddressKHR {
                        device_address: self.scene.slice_address(destination)?,
                    })
                    .mode(vk::CopyMicromapModeEXT::from_raw(*mode as i32));
                unsafe { copy(buffer, &info) };
            }
            Command::CopyMemoryToMicromap {
                source,
                destination,
                mode,
            } => {
                let Some(copy) = self.realm().optional.cmd_copy_memory_to_micromap else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_opacity_micromap, which the capture deserializes a micromap with",
                    ));
                };
                let info = vk::CopyMemoryToMicromapInfoEXT::default()
                    .src(vk::DeviceOrHostAddressConstKHR {
                        device_address: self.scene.slice_address(source)?,
                    })
                    .dst(self.scene.micromap(*destination)?.handle)
                    .mode(vk::CopyMicromapModeEXT::from_raw(*mode as i32));
                unsafe { copy(buffer, &info) };
            }
            Command::WriteMicromapsProperties {
                micromaps,
                query_type,
                pool,
                first,
            } => {
                let Some(write) = self.realm().optional.cmd_write_micromaps_properties else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_opacity_micromap, which the capture queries a micromap with",
                    ));
                };
                if let Some(query_pool) = self.scene.query_pool(*pool)? {
                    let handles = micromaps
                        .iter()
                        .map(|micromap| self.scene.micromap(*micromap))
                        .collect::<Result<Vec<_>, _>>()?
                        .into_iter()
                        .map(|micromap| micromap.handle)
                        .collect::<Vec<_>>();
                    unsafe {
                        write(
                            buffer,
                            handles.len() as u32,
                            handles.as_ptr(),
                            vk::QueryType::from_raw(*query_type as i32),
                            query_pool,
                            *first,
                        )
                    };
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::ResetQueryPool { pool, first, count } => {
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    unsafe {
                        self.realm()
                            .device
                            .cmd_reset_query_pool(buffer, handle, *first, *count)
                    };
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::BeginQuery {
                pool,
                query,
                flags,
                index,
            } => {
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    let flags = vk::QueryControlFlags::from_raw(*flags);
                    if *index == 0 {
                        unsafe {
                            self.realm()
                                .device
                                .cmd_begin_query(buffer, handle, *query, flags)
                        };
                    } else {
                        let Some(begin) = self.realm().optional.begin_query_indexed else {
                            return Err(Error::UnsupportedCommand("indexed query begin"));
                        };
                        unsafe { begin(buffer, handle, *query, flags, *index) };
                    }
                    self.open_queries.push((buffer, handle, *query));
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::EndQuery { pool, query, index } => {
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    if *index == 0 {
                        unsafe { self.realm().device.cmd_end_query(buffer, handle, *query) };
                    } else {
                        let Some(end) = self.realm().optional.end_query_indexed else {
                            return Err(Error::UnsupportedCommand("indexed query end"));
                        };
                        unsafe { end(buffer, handle, *query, *index) };
                    }
                    if let Some(position) = self
                        .open_queries
                        .iter()
                        .rposition(|(_, candidate, index)| *candidate == handle && *index == *query)
                    {
                        self.open_queries.remove(position);
                    }
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::WriteTimestamp {
                stage,
                pool,
                query,
                sync2,
            } => {
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    if *sync2 {
                        unsafe {
                            self.realm().device.cmd_write_timestamp2(
                                buffer,
                                vk::PipelineStageFlags2::from_raw(*stage),
                                handle,
                                *query,
                            )
                        };
                    } else {
                        unsafe {
                            self.realm().device.cmd_write_timestamp(
                                buffer,
                                vk::PipelineStageFlags::from_raw(*stage as u32),
                                handle,
                                *query,
                            )
                        };
                    }
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::CopyQueryPoolResults {
                pool,
                first,
                count,
                destination,
                offset,
                stride,
                flags,
            } => {
                self.note_query_result_spans(
                    capture,
                    *pool,
                    *count,
                    *destination,
                    *offset,
                    *stride,
                    *flags,
                );
                if let Some(handle) = self.scene.query_pool(*pool)? {
                    let target = *self
                        .scene
                        .buffers
                        .get(destination)
                        .ok_or(Error::MissingObject(destination.raw()))?;
                    unsafe {
                        self.realm().device.cmd_copy_query_pool_results(
                            buffer,
                            handle,
                            *first,
                            *count,
                            target,
                            *offset,
                            *stride,
                            vk::QueryResultFlags::from_raw(*flags),
                        )
                    };
                } else {
                    self.skipped_query_commands += 1;
                }
            }
            Command::SetEvent {
                event,
                dependency,
                sync2,
            } => {
                let handle = self.scene.event(*event)?;
                if *sync2 {
                    match dependency {
                        Some(dependency) => {
                            let mut unused = Vec::new();
                            let barriers = self.dependency_barriers(
                                &dependency.memory_barriers,
                                &dependency.buffer_barriers,
                                &dependency.image_barriers,
                                &dependency.tensor_barriers,
                                &mut unused,
                            )?;
                            let info = barriers.info(dependency.dependency_flags);
                            unsafe {
                                self.realm().device.cmd_set_event2(buffer, handle, &info);
                            }
                        }
                        None => unsafe {
                            (self.realm().device.fp_v1_3().cmd_set_event2)(
                                buffer,
                                handle,
                                std::ptr::null(),
                            );
                        },
                    }
                } else {
                    let Some(dependency) = dependency else {
                        return Err(Error::UnsupportedCommand("set event without a stage"));
                    };
                    unsafe {
                        self.realm().device.cmd_set_event(
                            buffer,
                            handle,
                            vk::PipelineStageFlags::from_raw(dependency.source_stage as u32),
                        );
                    }
                }
            }
            Command::ResetEvent {
                event,
                stage,
                sync2,
            } => {
                let handle = self.scene.event(*event)?;
                if *sync2 {
                    unsafe {
                        self.realm().device.cmd_reset_event2(
                            buffer,
                            handle,
                            vk::PipelineStageFlags2::from_raw(*stage),
                        );
                    }
                } else {
                    unsafe {
                        self.realm().device.cmd_reset_event(
                            buffer,
                            handle,
                            vk::PipelineStageFlags::from_raw(*stage as u32),
                        );
                    }
                }
            }
            Command::WaitEvents {
                events,
                dependencies,
                sync2,
            } => {
                let handles: Vec<vk::Event> = events
                    .iter()
                    .map(|event| self.scene.event(*event))
                    .collect::<Result<_, _>>()?;
                let dropped: Vec<bool> = events
                    .iter()
                    .map(|event| self.neutralized_events.contains(event))
                    .collect();
                if *sync2 {
                    if dependencies.len() != handles.len() {
                        return Err(Error::UnsupportedCommand(
                            "wait events without one dependency per event",
                        ));
                    }
                    let mut updates = Vec::new();
                    let mut sets = Vec::with_capacity(dependencies.len());
                    for dependency in dependencies {
                        sets.push(self.dependency_barriers(
                            &dependency.memory_barriers,
                            &dependency.buffer_barriers,
                            &dependency.image_barriers,
                            &dependency.tensor_barriers,
                            &mut updates,
                        )?);
                    }
                    let infos: Vec<vk::DependencyInfo<'_>> = sets
                        .iter()
                        .zip(dependencies)
                        .map(|(barriers, dependency)| barriers.info(dependency.dependency_flags))
                        .collect();
                    let kept: Vec<usize> = (0..handles.len())
                        .filter(|index| !dropped[*index])
                        .collect();
                    if !kept.is_empty() {
                        let kept_handles: Vec<vk::Event> =
                            kept.iter().map(|index| handles[*index]).collect();
                        let kept_infos: Vec<vk::DependencyInfo<'_>> =
                            kept.iter().map(|index| infos[*index]).collect();
                        unsafe {
                            self.realm().device.cmd_wait_events2(
                                buffer,
                                &kept_handles,
                                &kept_infos,
                            );
                        }
                    }
                    for index in (0..handles.len()).filter(|index| dropped[*index]) {
                        unsafe {
                            self.realm()
                                .device
                                .cmd_pipeline_barrier2(buffer, &infos[index]);
                        }
                    }
                    for (image, range, layout) in updates {
                        self.scene.apply_layout(image, &range, layout);
                    }
                } else {
                    let Some(dependency) = dependencies.first() else {
                        return Err(Error::UnsupportedCommand(
                            "wait events without a dependency",
                        ));
                    };
                    if dependencies
                        .iter()
                        .any(|dependency| !dependency.tensor_barriers.is_empty())
                    {
                        return Err(Error::UnsupportedCapture(
                            "a legacy pipeline barrier or event wait carries tensor barriers, which only synchronization2 can express".to_owned(),
                        ));
                    }
                    if dependencies.iter().any(|dependency| {
                        dependency.memory_barriers.iter().any(|barrier| {
                            barrier.source_access_3 != 0 || barrier.destination_access_3 != 0
                        }) || dependency.buffer_barriers.iter().any(|barrier| {
                            barrier.source_access_3 != 0 || barrier.destination_access_3 != 0
                        }) || dependency.image_barriers.iter().any(|barrier| {
                            barrier.source_access_3 != 0 || barrier.destination_access_3 != 0
                        })
                    }) {
                        return Err(Error::UnsupportedCapture(
                            "a legacy pipeline barrier or event wait carries extended access flags, which only synchronization2 can express".to_owned(),
                        ));
                    }
                    let memory: Vec<vk::MemoryBarrier> = dependency
                        .memory_barriers
                        .iter()
                        .map(|barrier| {
                            vk::MemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::from_raw(
                                    barrier.source_access as u32,
                                ))
                                .dst_access_mask(vk::AccessFlags::from_raw(
                                    barrier.destination_access as u32,
                                ))
                        })
                        .collect();
                    let mut buffers: Vec<vk::BufferMemoryBarrier> =
                        Vec::with_capacity(dependency.buffer_barriers.len());
                    for barrier in &dependency.buffer_barriers {
                        let Some(id) = barrier.buffer else {
                            return Err(Error::UnsupportedCommand(
                                "wait events barrier without an object",
                            ));
                        };
                        buffers.push(
                            vk::BufferMemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::from_raw(
                                    barrier.source_access as u32,
                                ))
                                .dst_access_mask(vk::AccessFlags::from_raw(
                                    barrier.destination_access as u32,
                                ))
                                .buffer(self.scene.buffer(id)?)
                                .offset(barrier.offset)
                                .size(barrier.size),
                        );
                    }
                    let mut images: Vec<vk::ImageMemoryBarrier> =
                        Vec::with_capacity(dependency.image_barriers.len());
                    let mut updates: Vec<(ObjectId, SubresourceRange, u32)> = Vec::new();
                    for barrier in &dependency.image_barriers {
                        let Some(image) = barrier.image else {
                            return Err(Error::UnsupportedCommand(
                                "wait events barrier without an object",
                            ));
                        };
                        let handle = self.scene.image(image)?;
                        let concurrent = self.scene.sharing_is_concurrent(image);
                        let runs = self
                            .scene
                            .layouts
                            .get(&image)
                            .map(|layouts| {
                                layouts.runs(
                                    barrier.range.aspect,
                                    barrier.range.base_mip_level,
                                    barrier.range.level_count,
                                    barrier.range.base_array_layer,
                                    barrier.range.layer_count,
                                )
                            })
                            .unwrap_or_default();
                        let transitions: Vec<godray_model::vulkan::LayoutTransition> =
                            if runs.is_empty() {
                                vec![godray_model::vulkan::LayoutTransition {
                                    range: barrier.range,
                                    from: barrier.old_layout,
                                }]
                            } else {
                                runs.iter()
                                    .map(|run| godray_model::vulkan::LayoutTransition {
                                        range: run.range,
                                        from: run.layout,
                                    })
                                    .collect()
                            };
                        let transitions =
                            match godray_model::vulkan::single_aspect_layout(barrier.new_layout) {
                                Some(_) => transitions,
                                None => godray_model::vulkan::merge_depth_stencil(transitions),
                            };
                        for transition in transitions {
                            images.push(
                                vk::ImageMemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::from_raw(
                                        barrier.source_access as u32,
                                    ))
                                    .dst_access_mask(vk::AccessFlags::from_raw(
                                        barrier.destination_access as u32,
                                    ))
                                    .old_layout(self.recorded_image_layout(transition.from))
                                    .new_layout(image_layout(barrier.new_layout))
                                    .src_queue_family_index(if concurrent {
                                        vk::QUEUE_FAMILY_IGNORED
                                    } else {
                                        barrier.source_queue_family
                                    })
                                    .dst_queue_family_index(if concurrent {
                                        vk::QUEUE_FAMILY_IGNORED
                                    } else {
                                        barrier.destination_queue_family
                                    })
                                    .image(handle)
                                    .subresource_range(subresource_range(
                                        &self.scene.native_range(image, &transition.range),
                                    )),
                            );
                            updates.push((image, transition.range, barrier.new_layout));
                        }
                    }
                    let source_stage =
                        vk::PipelineStageFlags::from_raw(dependency.source_stage as u32);
                    let destination_stage =
                        vk::PipelineStageFlags::from_raw(dependency.destination_stage as u32);
                    let kept: Vec<vk::Event> = handles
                        .iter()
                        .zip(&dropped)
                        .filter(|(_, drop)| !**drop)
                        .map(|(handle, _)| *handle)
                        .collect();
                    unsafe {
                        if kept.is_empty() {
                            self.realm().device.cmd_pipeline_barrier(
                                buffer,
                                source_stage,
                                destination_stage,
                                vk::DependencyFlags::empty(),
                                &memory,
                                &buffers,
                                &images,
                            );
                        } else {
                            self.realm().device.cmd_wait_events(
                                buffer,
                                &kept,
                                source_stage,
                                destination_stage,
                                &memory,
                                &buffers,
                                &images,
                            );
                        }
                    }
                    for (image, range, layout) in updates {
                        self.scene.apply_layout(image, &range, layout);
                    }
                }
            }
            Command::ConditionalRenderingBegin {
                buffer: condition,
                offset,
                flags,
                address_flags,
            } => {
                if *address_flags != 0 {
                    let Some(begin) = self.realm().optional.cmd_begin_conditional_rendering2 else {
                        return Err(Error::MissingExtension("VK_KHR_device_address_commands"));
                    };
                    let info = crate::address::ConditionalRenderingBeginInfo2 {
                        s_type:
                            crate::address::STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_2_EXT,
                        p_next: std::ptr::null(),
                        address_range: crate::address::DeviceAddressRange {
                            address: self.scene.buffer_address(*condition)? + *offset,
                            size: buffer_range_size(&self.scene, *condition, *offset, 4),
                        },
                        address_flags: *address_flags,
                        flags: vk::ConditionalRenderingFlagsEXT::from_raw(*flags),
                    };
                    unsafe { begin(buffer, &info) };
                } else {
                    let Some(begin) = self.realm().optional.begin_conditional_rendering else {
                        return Err(Error::UnsupportedCommand("conditional rendering"));
                    };
                    let handle = self.scene.buffer(*condition)?;
                    let info = vk::ConditionalRenderingBeginInfoEXT::default()
                        .buffer(handle)
                        .offset(*offset)
                        .flags(vk::ConditionalRenderingFlagsEXT::from_raw(*flags));
                    unsafe { begin(buffer, &info) };
                }
            }
            Command::ConditionalRenderingEnd => {
                let Some(end) = self.realm().optional.end_conditional_rendering else {
                    return Err(Error::UnsupportedCommand("conditional rendering"));
                };
                unsafe { end(buffer) };
            }
            Command::ExecuteGeneratedCommands { info } => match info {
                godray_model::vulkan::GeneratedCommandsInfo::Ext(info) => {
                    let layout = match capture.objects.get(info.layout).map(|entry| &entry.object) {
                        Some(Object::IndirectCommandsLayoutExt(layout)) => layout,
                        _ => {
                            return Err(Error::UnsupportedCommand(
                                "generated commands without a captured layout",
                            ));
                        }
                    };
                    let action = layout.action().ok_or(Error::UnsupportedCommand(
                        "generated commands without an action token",
                    ))?;
                    let bind_point = if action.is_dispatch() {
                        COMPUTE_BIND_POINT
                    } else if action.is_ray_tracing() {
                        RAY_TRACING_BIND_POINT
                    } else {
                        GRAPHICS_BIND_POINT
                    };
                    let pipeline = self
                        .bound_pipelines
                        .get(&(buffer, bind_point))
                        .copied()
                        .map(|pipeline| self.scene.pipeline(pipeline))
                        .transpose()?;
                    let execution_set = if info.execution_set.is_none() {
                        0
                    } else {
                        self.scene.indirect_execution_set(info.execution_set)?
                    };
                    let shader_handles: Vec<vk::ShaderEXT> = info
                        .shaders
                        .iter()
                        .map(|shader| {
                            self.scene
                                .shader_objects
                                .get(shader)
                                .copied()
                                .ok_or(Error::MissingObject(shader.raw()))
                        })
                        .collect::<Result<_, _>>()?;
                    let shader_raw: Vec<u64> = shader_handles
                        .iter()
                        .map(|shader| shader.as_raw())
                        .collect();
                    let shader_info = GeneratedCommandsShaderInfo {
                        s_type: STRUCTURE_TYPE_GENERATED_COMMANDS_SHADER_INFO_EXT,
                        p_next: std::ptr::null_mut(),
                        shader_count: u32::try_from(shader_raw.len()).unwrap_or(u32::MAX),
                        p_shaders: if shader_raw.is_empty() {
                            std::ptr::null()
                        } else {
                            shader_raw.as_ptr()
                        },
                    };
                    if execution_set == 0 && shader_raw.is_empty() {
                        pipeline.ok_or(Error::UnsupportedCommand(
                            "generated commands without a bound pipeline or shader objects",
                        ))?;
                    }
                    let pipeline_info = GeneratedCommandsPipelineInfo {
                        s_type: STRUCTURE_TYPE_GENERATED_COMMANDS_PIPELINE_INFO_EXT,
                        p_next: std::ptr::null(),
                        pipeline: pipeline.unwrap_or(vk::Pipeline::null()).as_raw(),
                    };
                    let mut raw = GeneratedCommandsInfoExt {
                        s_type: STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_EXT,
                        p_next: std::ptr::null(),
                        shader_stages: info.shader_stages,
                        execution_set,
                        layout: self.scene.indirect_layout(info.layout)?,
                        indirect_address: self.scene.slice_address(&info.indirect)?,
                        indirect_address_size: info.indirect_size,
                        preprocess_address: if info.preprocess.buffer.is_none() {
                            0
                        } else {
                            self.scene.slice_address(&info.preprocess)?
                        },
                        preprocess_size: info.preprocess_size,
                        max_sequence_count: info.max_sequence_count,
                        sequence_count_address: match info.sequence_count {
                            Some(sequence_count) => self.scene.slice_address(&sequence_count)?,
                            None => 0,
                        },
                        max_draw_count: info.max_draw_count,
                    };
                    if execution_set == 0 && !shader_raw.is_empty() {
                        raw.p_next = (&shader_info as *const GeneratedCommandsShaderInfo).cast();
                    } else if execution_set == 0 {
                        raw.p_next =
                            (&pipeline_info as *const GeneratedCommandsPipelineInfo).cast();
                    }
                    let Some(execute) = self.realm().indirect.execute else {
                        return Err(Error::MissingExtension("VK_EXT_device_generated_commands"));
                    };
                    if info.is_preprocessed {
                        let Some(preprocess) = self.realm().indirect.preprocess else {
                            return Err(Error::MissingExtension(
                                "VK_EXT_device_generated_commands",
                            ));
                        };
                        let queue = self
                            .realm()
                            .family_queues
                            .get(&family)
                            .copied()
                            .ok_or(Error::MissingQueueFamily(family))?;
                        self.realm().one_shot(queue, family, |command| {
                            unsafe { preprocess(command, &raw, buffer) };
                            Ok::<(), Error>(())
                        })??;
                    }
                    unsafe { execute(buffer, u32::from(info.is_preprocessed), &raw) };
                    if !info.preprocess.buffer.is_none() && info.preprocess_size != 0 {
                        self.nondeterministic
                            .entry(info.preprocess.buffer)
                            .or_default()
                            .push(crate::patch::Span {
                                offset: info.preprocess.offset,
                                width: info.preprocess_size,
                            });
                    }
                }
                godray_model::vulkan::GeneratedCommandsInfo::Nv(info) => {
                    let layout = match capture.objects.get(info.layout).map(|entry| &entry.object) {
                        Some(Object::IndirectCommandsLayoutNv(layout)) => layout,
                        _ => {
                            return Err(Error::UnsupportedCommand(
                                "NV generated commands without a captured layout",
                            ));
                        }
                    };
                    layout.action().ok_or(Error::UnsupportedCommand(
                        "NV generated commands without an action token",
                    ))?;
                    let pipeline = if info.pipeline.is_none() {
                        vk::Pipeline::null()
                    } else {
                        self.scene.pipeline(info.pipeline)?
                    };
                    let streams = info
                        .streams
                        .iter()
                        .map(|stream| -> Result<vk::IndirectCommandsStreamNV, Error> {
                            Ok(vk::IndirectCommandsStreamNV::default()
                                .buffer(self.scene.buffer(stream.buffer)?)
                                .offset(stream.offset))
                        })
                        .collect::<Result<Vec<_>, Error>>()?;
                    let count = info.count_buffer;
                    let index = info.index_buffer;
                    let raw = vk::GeneratedCommandsInfoNV::default()
                        .pipeline_bind_point(vk::PipelineBindPoint::from_raw(
                            i32::try_from(info.bind_point).unwrap_or(i32::MAX),
                        ))
                        .pipeline(pipeline)
                        .indirect_commands_layout(vk::IndirectCommandsLayoutNV::from_raw(
                            self.scene.indirect_layout(info.layout)?,
                        ))
                        .streams(&streams)
                        .sequences_count(info.sequences_count)
                        .preprocess_buffer(if info.preprocess.buffer.is_none() {
                            vk::Buffer::null()
                        } else {
                            self.scene.buffer(info.preprocess.buffer)?
                        })
                        .preprocess_offset(info.preprocess.offset)
                        .preprocess_size(info.preprocess_size)
                        .sequences_count_buffer(match count {
                            Some(count) => self.scene.buffer(count.buffer)?,
                            None => vk::Buffer::null(),
                        })
                        .sequences_count_offset(count.map_or(0, |count| count.offset))
                        .sequences_index_buffer(match index {
                            Some(index) => self.scene.buffer(index.buffer)?,
                            None => vk::Buffer::null(),
                        })
                        .sequences_index_offset(index.map_or(0, |index| index.offset));
                    let Some(execute) = self.realm().indirect.execute_nv else {
                        return Err(Error::MissingExtension("VK_NV_device_generated_commands"));
                    };
                    if info.is_preprocessed {
                        let Some(preprocess) = self.realm().indirect.preprocess_nv else {
                            return Err(Error::MissingExtension("VK_NV_device_generated_commands"));
                        };
                        let queue = self
                            .realm()
                            .family_queues
                            .get(&family)
                            .copied()
                            .ok_or(Error::MissingQueueFamily(family))?;
                        self.realm().one_shot(queue, family, |command| {
                            unsafe { preprocess(command, &raw) };
                            Ok::<(), Error>(())
                        })??;
                    }
                    unsafe { execute(buffer, u32::from(info.is_preprocessed), &raw) };
                    if !info.preprocess.buffer.is_none() && info.preprocess_size != 0 {
                        self.nondeterministic
                            .entry(info.preprocess.buffer)
                            .or_default()
                            .push(crate::patch::Span {
                                offset: info.preprocess.offset,
                                width: info.preprocess_size,
                            });
                    }
                }
            },
        }
        Ok(())
    }

    fn begin_render_pass(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        command: &Command,
        passes: &mut Vec<PassState>,
    ) -> Result<(), Error> {
        let Command::BeginRenderPass {
            framebuffer,
            render_pass,
            render_area,
            subpass_contents,
            clear_values,
            attachments,
            sample_locations,
            device_group,
            performance_counters,
        } = command
        else {
            unreachable!("render pass begin requires a begin render pass command");
        };
        if !passes.is_empty() {
            return Err(Error::UnsupportedCommand("nested render pass"));
        }
        let mut framebuffer_handle = *self
            .scene
            .framebuffers
            .get(framebuffer)
            .ok_or(Error::MissingObject(framebuffer.raw()))?;
        let render_pass_object = capture
            .render_pass(*render_pass)
            .ok_or(Error::MissingObject(render_pass.raw()))?;
        let framebuffer_object = capture.framebuffer(*framebuffer);
        let imageless = framebuffer_object.is_some_and(|framebuffer| {
            framebuffer.flags & vk::FramebufferCreateFlags::IMAGELESS.as_raw() != 0
        });
        let views: Vec<ObjectId> = match framebuffer_object {
            Some(_) if !attachments.is_empty() => attachments.clone(),
            Some(framebuffer) => framebuffer.attachments.clone(),
            None => attachments.clone(),
        };
        for (index, view) in views.iter().enumerate() {
            if let Some(attachment) = render_pass_object.attachments.get(index)
                && let Some((image, range)) = self.view_layout(*view)
            {
                let initial = attachment.initial_layout;
                let stencil = attachment.stencil_initial_layout;
                self.ensure_attachment_layouts(buffer, image, &range, initial, stencil)?;
            }
        }
        let area = rect(render_area);
        let clears: Vec<vk::ClearValue> = clear_values.iter().copied().map(raw_clear).collect();
        let render_pass_handle = *self
            .scene
            .render_passes
            .get(render_pass)
            .ok_or(Error::MissingObject(render_pass.raw()))?;
        if imageless && !attachments.is_empty() {
            let mut specs: Vec<(u32, u32, u32, u32, u32, Vec<vk::Format>)> =
                Vec::with_capacity(attachments.len());
            let mut complete = true;
            for (index, view) in attachments.iter().enumerate() {
                let Some(image) = self.scene.view_images.get(view).copied() else {
                    complete = false;
                    break;
                };
                let Some(contract) = self.scene.image_contracts.get(&image).cloned() else {
                    complete = false;
                    break;
                };
                let usage = self
                    .scene
                    .view_usages
                    .get(view)
                    .copied()
                    .unwrap_or(contract.usage);
                let captured = framebuffer_object.and_then(|fb| fb.attachment_images.get(index));
                let view_formats: Vec<vk::Format> = if !contract.view_formats.is_empty() {
                    contract.view_formats.clone()
                } else {
                    captured
                        .map(|entry| {
                            entry
                                .view_formats
                                .iter()
                                .map(|format| vk::Format::from_raw(*format as i32))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let width = captured.map_or(contract.width, |entry| entry.extent[0]);
                let height = captured.map_or(contract.height, |entry| entry.extent[1]);
                let layers = captured.map_or(contract.layers, |entry| entry.layers);
                specs.push((contract.flags, usage, width, height, layers, view_formats));
            }
            if complete {
                let key: Vec<(u32, u32)> = specs.iter().map(|spec| (spec.0, spec.1)).collect();
                let current = self
                    .scene
                    .patched_framebuffer_contracts
                    .get(framebuffer)
                    .is_some_and(|existing| *existing == key);
                if !current {
                    let formats: Vec<Vec<vk::Format>> =
                        specs.iter().map(|spec| spec.5.clone()).collect();
                    let infos: Vec<vk::FramebufferAttachmentImageInfo<'_>> = specs
                        .iter()
                        .enumerate()
                        .map(|(index, spec)| {
                            vk::FramebufferAttachmentImageInfo::default()
                                .flags(vk::ImageCreateFlags::from_raw(spec.0))
                                .usage(vk::ImageUsageFlags::from_raw(spec.1))
                                .width(spec.2)
                                .height(spec.3)
                                .layer_count(spec.4)
                                .view_formats(&formats[index])
                        })
                        .collect();
                    let mut attachments_create = vk::FramebufferAttachmentsCreateInfo::default()
                        .attachment_image_infos(&infos);
                    let object =
                        framebuffer_object.ok_or(Error::MissingObject(framebuffer.raw()))?;
                    let create = vk::FramebufferCreateInfo::default()
                        .flags(vk::FramebufferCreateFlags::from_raw(object.flags))
                        .render_pass(render_pass_handle)
                        .width(object.extent[0])
                        .height(object.extent[1])
                        .layers(object.layers.max(1))
                        .attachment_count(infos.len() as u32)
                        .push_next(&mut attachments_create);
                    let realm = self.scene.owner(*framebuffer)?;
                    let handle = unsafe {
                        self.federation
                            .realm(realm)
                            .device
                            .create_framebuffer(&create, None)
                    }
                    .map_err(|source| Error::Vulkan {
                        call: "vkCreateFramebuffer",
                        source,
                    })?;
                    let slot = self
                        .scene
                        .framebuffers
                        .get_mut(framebuffer)
                        .ok_or(Error::MissingObject(framebuffer.raw()))?;
                    let old = std::mem::replace(slot, handle);
                    self.scene.retired_framebuffers.push((*framebuffer, old));
                    self.scene
                        .patched_framebuffer_contracts
                        .insert(*framebuffer, key);
                    framebuffer_handle = handle;
                }
            }
        }
        let mut info = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass_handle)
            .framebuffer(framebuffer_handle)
            .render_area(area)
            .clear_values(&clears);
        let attachment_handles: Vec<vk::ImageView> = attachments
            .iter()
            .map(|view| {
                self.scene
                    .views
                    .get(view)
                    .copied()
                    .ok_or(Error::MissingObject(view.raw()))
            })
            .collect::<Result<_, _>>()?;
        let mut begin_attachments =
            vk::RenderPassAttachmentBeginInfo::default().attachments(&attachment_handles);
        if imageless {
            info = info.push_next(&mut begin_attachments);
        }
        let mut location_tables: Vec<Vec<vk::SampleLocationEXT>> = sample_locations
            .iter()
            .map(|locations| {
                locations
                    .locations
                    .iter()
                    .map(|location| vk::SampleLocationEXT {
                        x: location.x,
                        y: location.y,
                    })
                    .collect()
            })
            .collect();
        let location_infos: Vec<vk::SampleLocationsInfoEXT> = sample_locations
            .iter()
            .zip(location_tables.iter_mut())
            .map(|(locations, table)| {
                vk::SampleLocationsInfoEXT::default()
                    .sample_locations_per_pixel(vk::SampleCountFlags::from_raw(locations.samples))
                    .sample_location_grid_size(vk::Extent2D {
                        width: locations.grid[0],
                        height: locations.grid[1],
                    })
                    .sample_locations(table)
            })
            .collect();
        let subpass_locations: Vec<vk::SubpassSampleLocationsEXT> = sample_locations
            .iter()
            .zip(location_infos.iter())
            .map(|(locations, info)| {
                vk::SubpassSampleLocationsEXT::default()
                    .subpass_index(locations.subpass)
                    .sample_locations_info(*info)
            })
            .collect();
        let mut begin_locations = if sample_locations.is_empty() {
            None
        } else {
            Some(
                vk::RenderPassSampleLocationsBeginInfoEXT::default()
                    .post_subpass_sample_locations(&subpass_locations),
            )
        };
        if let Some(locations) = begin_locations.as_mut() {
            info = info.push_next(locations);
        }
        let device_group_areas: Vec<vk::Rect2D> = device_group
            .as_ref()
            .map(|group| {
                group
                    .render_areas
                    .iter()
                    .map(|area| vk::Rect2D {
                        offset: vk::Offset2D {
                            x: area.offset[0],
                            y: area.offset[1],
                        },
                        extent: vk::Extent2D {
                            width: area.extent[0],
                            height: area.extent[1],
                        },
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut device_group_info = device_group.as_ref().map(|group| {
            vk::DeviceGroupRenderPassBeginInfo::default()
                .device_mask(group.device_mask)
                .device_render_areas(&device_group_areas)
        });
        if let Some(group) = device_group_info.as_mut() {
            info = info.push_next(group);
        }
        let counter_addresses: Vec<vk::DeviceAddress> = performance_counters
            .iter()
            .flat_map(|counters| counters.counter_addresses.iter())
            .map(|slice| match slice {
                Some(slice) => self.scene.slice_address(slice),
                None => Ok(0),
            })
            .collect::<Result<_, _>>()?;
        let counter_indices: Vec<u32> = performance_counters
            .as_ref()
            .map_or_else(Vec::new, |counters| counters.counter_indices.clone());
        let mut performance = performance_counters
            .as_ref()
            .map(
                |counters| -> Result<
                    godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm,
                    Error,
                > {
                    let address_count = u32::try_from(counter_addresses.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "render pass performance counter address count exceeds 32 bits"
                                .to_owned(),
                        )
                    })?;
                    let index_count = u32::try_from(counter_indices.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "render pass performance counter index count exceeds 32 bits"
                                .to_owned(),
                        )
                    })?;
                    Ok(godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm {
                        s_type: godray_model::vulkan::performance_counters::STRUCTURE_TYPE_RENDER_PASS_PERFORMANCE_COUNTERS_BY_REGION_BEGIN_INFO_ARM,
                        p_next: info.p_next,
                        counter_address_count: address_count,
                        p_counter_addresses: if counter_addresses.is_empty() {
                            std::ptr::null()
                        } else {
                            counter_addresses.as_ptr()
                        },
                        serialize_regions: u32::from(counters.serialize_regions),
                        counter_index_count: index_count,
                        p_counter_indices: if counter_indices.is_empty() {
                            std::ptr::null()
                        } else {
                            counter_indices.as_ptr()
                        },
                    })
                },
            )
            .transpose()?;
        if let Some(performance) = performance.as_mut() {
            info.p_next = (performance
                as *const godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm)
                .cast();
        }
        unsafe {
            self.realm().device.cmd_begin_render_pass(
                buffer,
                &info,
                vk::SubpassContents::from_raw(*subpass_contents as i32),
            )
        };
        passes.push(PassState::RenderPass {
            render_pass: render_pass_handle,
            framebuffer: framebuffer_handle,
            subpass: 0,
            render_pass_id: *render_pass,
            views: views.clone(),
            profile: None,
        });
        self.enter_subpass_layouts(capture, *render_pass, &views, 0);
        self.enter_attachments(&views);
        Ok(())
    }

    fn enter_attachments(&mut self, views: &[ObjectId]) {
        self.active_attachments.clear();
        for view in views {
            if let Some((image, _)) = self.scene.view_range(*view) {
                self.active_attachments.insert(image);
            }
        }
    }

    fn begin_rendering(
        &mut self,
        buffer: vk::CommandBuffer,
        command: &Command,
        passes: &mut Vec<PassState>,
    ) -> Result<(), Error> {
        let Command::BeginRendering {
            flags,
            layer_count,
            area,
            view_mask,
            colors,
            depth,
            stencil,
            shading_rate,
            density_map,
            tile_shading,
            multisampled_render_to_single_sampled,
            device_group,
            performance_counters,
        } = command
        else {
            unreachable!("dynamic rendering begin requires a begin rendering command");
        };
        let force = |attachment: &godray_model::vulkan::Attachment| {
            let mut attachment = attachment.clone();
            attachment.store_op = preserved_store(attachment.store_op);
            attachment
        };
        let colors: Vec<godray_model::vulkan::Attachment> = colors.iter().map(force).collect();
        let depth = depth.as_ref().map(force);
        let stencil = stencil.as_ref().map(force);
        for attachment in colors.iter().chain(depth.iter()).chain(stencil.iter()) {
            self.ensure_rendering_attachment(buffer, attachment)?;
        }
        let rate_layouts: Vec<(ObjectId, u32)> = shading_rate
            .iter()
            .map(|rate| (rate.view, rate.layout))
            .chain(density_map.iter().map(|rate| (rate.view, rate.layout)))
            .collect();
        for (view, layout) in rate_layouts {
            if let Some((image, range)) = self.view_layout(view) {
                self.ensure_image_layout(buffer, image, &range, layout)?;
            }
        }
        let views: Vec<ObjectId> = colors
            .iter()
            .chain(depth.iter())
            .chain(stencil.iter())
            .flat_map(|attachment| [Some(attachment.view), attachment.resolve_view])
            .flatten()
            .collect();
        let feedback_enabled = self.realm().has_extension("VK_KHR_unified_image_layouts");
        let mut color_infos: Vec<vk::RenderingAttachmentInfo> = colors
            .iter()
            .map(|attachment| self.rendering_attachment(attachment))
            .collect::<Result<_, _>>()?;
        let mut color_flags: Vec<Option<RenderingAttachmentFlagsInfo>> =
            colors.iter().map(rendering_attachment_flags).collect();
        let mut color_feedback: Vec<Option<FeedbackLoopNode>> = colors
            .iter()
            .map(|attachment| feedback_loop_node(attachment, feedback_enabled))
            .collect();
        for ((info, flags), feedback) in color_infos
            .iter_mut()
            .zip(color_flags.iter_mut())
            .zip(color_feedback.iter_mut())
        {
            link_attachment_chain(info, flags.as_mut(), feedback.as_mut());
        }
        let mut depth_info = depth
            .as_ref()
            .map(|attachment| self.rendering_attachment(attachment))
            .transpose()?;
        let mut depth_flags = depth.as_ref().and_then(rendering_attachment_flags);
        let mut depth_feedback = depth
            .as_ref()
            .and_then(|attachment| feedback_loop_node(attachment, feedback_enabled));
        if let Some(info) = depth_info.as_mut() {
            link_attachment_chain(info, depth_flags.as_mut(), depth_feedback.as_mut());
        }
        let mut stencil_info = stencil
            .as_ref()
            .map(|attachment| self.rendering_attachment(attachment))
            .transpose()?;
        let mut stencil_flags = stencil.as_ref().and_then(rendering_attachment_flags);
        let mut stencil_feedback = stencil
            .as_ref()
            .and_then(|attachment| feedback_loop_node(attachment, feedback_enabled));
        if let Some(info) = stencil_info.as_mut() {
            link_attachment_chain(info, stencil_flags.as_mut(), stencil_feedback.as_mut());
        }
        let mut shading_rate_info = shading_rate
            .map(|rate| {
                let view = *self
                    .scene
                    .views
                    .get(&rate.view)
                    .ok_or(Error::MissingObject(rate.view.raw()))?;
                Ok::<_, Error>(
                    vk::RenderingFragmentShadingRateAttachmentInfoKHR::default()
                        .image_view(view)
                        .image_layout(image_layout(rate.layout))
                        .shading_rate_attachment_texel_size(vk::Extent2D {
                            width: rate.texel_size[0],
                            height: rate.texel_size[1],
                        }),
                )
            })
            .transpose()?;
        let mut density_map_info = density_map
            .map(|rate| {
                let view = *self
                    .scene
                    .views
                    .get(&rate.view)
                    .ok_or(Error::MissingObject(rate.view.raw()))?;
                Ok::<_, Error>(
                    vk::RenderingFragmentDensityMapAttachmentInfoEXT::default()
                        .image_view(view)
                        .image_layout(image_layout(rate.layout)),
                )
            })
            .transpose()?;
        let mut tile_info =
            tile_shading.map(|tile| crate::address::RenderPassTileShadingCreateInfoQcom {
                s_type: crate::address::STRUCTURE_TYPE_RENDER_PASS_TILE_SHADING_CREATE_INFO_QCOM,
                p_next: std::ptr::null(),
                flags: tile.flags,
                apron: vk::Extent2D {
                    width: tile.apron[0],
                    height: tile.apron[1],
                },
            });
        let mut msaa_info = multisampled_render_to_single_sampled.map(|info| {
            crate::address::MultisampledRenderToSingleSampledInfoExt {
                s_type:
                    crate::address::STRUCTURE_TYPE_MULTISAMPLED_RENDER_TO_SINGLE_SAMPLED_INFO_EXT,
                p_next: std::ptr::null(),
                enable: u32::from(info.enabled),
                rasterization_samples: info.rasterization_samples as i32,
            }
        });
        let mut info = vk::RenderingInfo::default()
            .flags(vk::RenderingFlags::from_raw(*flags))
            .render_area(rect(area))
            .layer_count(*layer_count)
            .view_mask(*view_mask)
            .color_attachments(&color_infos);
        if let Some(depth) = depth_info.as_ref() {
            info = info.depth_attachment(depth);
        }
        if let Some(stencil) = stencil_info.as_ref() {
            info = info.stencil_attachment(stencil);
        }
        if let Some(rate) = shading_rate_info.as_mut() {
            info = info.push_next(rate);
        }
        if let Some(density) = density_map_info.as_mut() {
            info = info.push_next(density);
        }
        if let Some(tile) = tile_info.as_mut() {
            tile.p_next = info.p_next;
            info.p_next =
                (tile as *const crate::address::RenderPassTileShadingCreateInfoQcom).cast();
        }
        if let Some(msaa) = msaa_info.as_mut() {
            msaa.p_next = info.p_next;
            info.p_next =
                (msaa as *const crate::address::MultisampledRenderToSingleSampledInfoExt).cast();
        }
        let device_group_areas: Vec<vk::Rect2D> = device_group
            .as_ref()
            .map(|group| {
                group
                    .render_areas
                    .iter()
                    .map(|area| vk::Rect2D {
                        offset: vk::Offset2D {
                            x: area.offset[0],
                            y: area.offset[1],
                        },
                        extent: vk::Extent2D {
                            width: area.extent[0],
                            height: area.extent[1],
                        },
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut device_group_info = device_group.as_ref().map(|group| {
            vk::DeviceGroupRenderPassBeginInfo::default()
                .device_mask(group.device_mask)
                .device_render_areas(&device_group_areas)
        });
        if let Some(group) = device_group_info.as_mut() {
            info = info.push_next(group);
        }
        let counter_addresses: Vec<vk::DeviceAddress> = performance_counters
            .iter()
            .flat_map(|counters| counters.counter_addresses.iter())
            .map(|slice| match slice {
                Some(slice) => self.scene.slice_address(slice),
                None => Ok(0),
            })
            .collect::<Result<_, _>>()?;
        let counter_indices: Vec<u32> = performance_counters
            .as_ref()
            .map_or_else(Vec::new, |counters| counters.counter_indices.clone());
        let mut performance = performance_counters
            .as_ref()
            .map(
                |counters| -> Result<
                    godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm,
                    Error,
                > {
                    let address_count = u32::try_from(counter_addresses.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "render pass performance counter address count exceeds 32 bits"
                                .to_owned(),
                        )
                    })?;
                    let index_count = u32::try_from(counter_indices.len()).map_err(|_| {
                        Error::UnsupportedCapture(
                            "render pass performance counter index count exceeds 32 bits"
                                .to_owned(),
                        )
                    })?;
                    Ok(godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm {
                        s_type: godray_model::vulkan::performance_counters::STRUCTURE_TYPE_RENDER_PASS_PERFORMANCE_COUNTERS_BY_REGION_BEGIN_INFO_ARM,
                        p_next: info.p_next,
                        counter_address_count: address_count,
                        p_counter_addresses: if counter_addresses.is_empty() {
                            std::ptr::null()
                        } else {
                            counter_addresses.as_ptr()
                        },
                        serialize_regions: u32::from(counters.serialize_regions),
                        counter_index_count: index_count,
                        p_counter_indices: if counter_indices.is_empty() {
                            std::ptr::null()
                        } else {
                            counter_indices.as_ptr()
                        },
                    })
                },
            )
            .transpose()?;
        if let Some(performance) = performance.as_mut() {
            info.p_next = (performance
                as *const godray_model::vulkan::performance_counters::RenderPassPerformanceCountersByRegionBeginInfoArm)
                .cast();
        }
        unsafe { self.realm().device.cmd_begin_rendering(buffer, &info) };
        self.in_rendering = true;
        passes.push(self.dynamic_pass_state(*flags, *view_mask, command));
        self.enter_attachments(&views);
        Ok(())
    }

    fn dynamic_pass_state(&self, flags: u32, view_mask: u32, command: &Command) -> PassState {
        let Command::BeginRendering {
            colors,
            depth,
            stencil,
            multisampled_render_to_single_sampled,
            ..
        } = command
        else {
            unreachable!("dynamic pass state requires a begin rendering command");
        };
        let mut formats = Vec::with_capacity(colors.len());
        let mut samples = vk::SampleCountFlags::TYPE_1;
        for attachment in colors {
            formats.push(
                self.scene
                    .view_formats
                    .get(&attachment.view)
                    .copied()
                    .unwrap_or(vk::Format::UNDEFINED),
            );
            samples = samples.max(self.attachment_samples(attachment));
        }
        if let Some(info) = multisampled_render_to_single_sampled
            && info.enabled
            && info.rasterization_samples != 0
        {
            samples = vk::SampleCountFlags::from_raw(info.rasterization_samples);
        }
        let depth_format = depth
            .as_ref()
            .and_then(|attachment| self.scene.view_formats.get(&attachment.view).copied())
            .unwrap_or(vk::Format::UNDEFINED);
        let stencil_format = stencil
            .as_ref()
            .and_then(|attachment| self.scene.view_formats.get(&attachment.view).copied())
            .unwrap_or(vk::Format::UNDEFINED);
        PassState::DynamicRendering {
            flags: vk::RenderingFlags::from_raw(flags),
            view_mask,
            colors: formats,
            depth: depth_format,
            stencil: stencil_format,
            samples,
            begin: Box::new(command.clone()),
            profile: None,
        }
    }

    fn attachment_samples(&self, attachment: &Attachment) -> vk::SampleCountFlags {
        self.scene
            .view_images
            .get(&attachment.view)
            .and_then(|image| self.scene.image_samples.get(image))
            .copied()
            .unwrap_or(vk::SampleCountFlags::TYPE_1)
    }

    fn stride_region(
        &self,
        region: &SbtRegion,
    ) -> Result<vk::StridedDeviceAddressRegionKHR, Error> {
        if region.buffer.is_none() {
            return Ok(vk::StridedDeviceAddressRegionKHR {
                device_address: 0,
                stride: 0,
                size: 0,
            });
        }
        Ok(vk::StridedDeviceAddressRegionKHR {
            device_address: self.scene.buffer_address(region.buffer)? + region.offset,
            stride: region.stride,
            size: region.size,
        })
    }

    fn optional_slice_address(
        &self,
        slice: godray_model::vulkan::BufferSlice,
    ) -> Result<u64, Error> {
        if slice.buffer.is_none() {
            Ok(0)
        } else {
            self.scene.slice_address(&slice)
        }
    }

    fn optional_region_address(
        &self,
        region: &godray_model::vulkan::SbtRegion,
    ) -> Result<crate::address::StridedDeviceAddressRegion, Error> {
        let device_address = if region.buffer.is_none() {
            0
        } else {
            self.scene
                .slice_address(&godray_model::vulkan::BufferSlice {
                    buffer: region.buffer,
                    offset: region.offset,
                })?
        };
        Ok(crate::address::StridedDeviceAddressRegion {
            device_address,
            stride: region.stride,
            size: region.size,
        })
    }

    fn build_cluster_acceleration_structure(
        &mut self,
        buffer: vk::CommandBuffer,
        build: &godray_model::vulkan::ClusterBuild,
    ) -> Result<(), Error> {
        let call = self
            .realm()
            .optional
            .cmd_build_cluster_acceleration_structure_indirect_nv
            .ok_or(Error::MissingExtension(
                "VK_NV_cluster_acceleration_structure",
            ))?;
        enum RawInput {
            Bottom(crate::address::ClusterAccelerationStructureClustersBottomLevelInputNv),
            Triangle(crate::address::ClusterAccelerationStructureTriangleClusterInputNv),
            Move(crate::address::ClusterAccelerationStructureMoveObjectsInputNv),
        }
        let raw_input = match &build.input {
            godray_model::vulkan::ClusterInput::ClustersBottomLevel {
                max_total_cluster_count,
                max_cluster_count_per_acceleration_structure,
            } => RawInput::Bottom(
                crate::address::ClusterAccelerationStructureClustersBottomLevelInputNv {
                    s_type: crate::address::STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_CLUSTERS_BOTTOM_LEVEL_INPUT_NV,
                    p_next: std::ptr::null(),
                    max_total_cluster_count: *max_total_cluster_count,
                    max_cluster_count_per_acceleration_structure: *max_cluster_count_per_acceleration_structure,
                },
            ),
            godray_model::vulkan::ClusterInput::TriangleCluster {
                vertex_format,
                max_geometry_index_value,
                max_cluster_unique_geometry_count,
                max_cluster_triangle_count,
                max_cluster_vertex_count,
                max_total_triangle_count,
                max_total_vertex_count,
                min_position_truncate_bit_count,
            } => RawInput::Triangle(
                crate::address::ClusterAccelerationStructureTriangleClusterInputNv {
                    s_type: crate::address::STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_TRIANGLE_CLUSTER_INPUT_NV,
                    p_next: std::ptr::null(),
                    vertex_format: *vertex_format as i32,
                    max_geometry_index_value: *max_geometry_index_value,
                    max_cluster_unique_geometry_count: *max_cluster_unique_geometry_count,
                    max_cluster_triangle_count: *max_cluster_triangle_count,
                    max_cluster_vertex_count: *max_cluster_vertex_count,
                    max_total_triangle_count: *max_total_triangle_count,
                    max_total_vertex_count: *max_total_vertex_count,
                    min_position_truncate_bit_count: *min_position_truncate_bit_count,
                },
            ),
            godray_model::vulkan::ClusterInput::MoveObjects {
                kind,
                no_move_overlap,
                max_moved_bytes,
            } => RawInput::Move(
                crate::address::ClusterAccelerationStructureMoveObjectsInputNv {
                    s_type: crate::address::STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_MOVE_OBJECTS_INPUT_NV,
                    p_next: std::ptr::null(),
                    ty: *kind as i32,
                    no_move_overlap: u32::from(*no_move_overlap),
                    max_moved_bytes: *max_moved_bytes,
                },
            ),
        };
        let op_input = match &raw_input {
            RawInput::Bottom(value) => crate::address::ClusterAccelerationStructureOpInputNv {
                p_clusters_bottom_level: value as *const _,
            },
            RawInput::Triangle(value) => crate::address::ClusterAccelerationStructureOpInputNv {
                p_triangle_clusters: value as *const _,
            },
            RawInput::Move(value) => crate::address::ClusterAccelerationStructureOpInputNv {
                p_move_objects: value as *const _,
            },
        };
        let info = crate::address::ClusterAccelerationStructureCommandsInfoNv {
            s_type: crate::address::STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_COMMANDS_INFO_NV,
            p_next: std::ptr::null(),
            input: crate::address::ClusterAccelerationStructureInputInfoNv {
                s_type: crate::address::STRUCTURE_TYPE_CLUSTER_ACCELERATION_STRUCTURE_INPUT_INFO_NV,
                p_next: std::ptr::null(),
                max_acceleration_structure_count: build.max_acceleration_structure_count,
                flags: build.flags,
                op_type: build.op_type as i32,
                op_mode: build.op_mode as i32,
                op_input,
            },
            dst_implicit_data: build
                .dst_implicit
                .map(|slice| self.optional_slice_address(slice))
                .transpose()?
                .unwrap_or(0),
            scratch_data: self.optional_slice_address(build.scratch)?,
            dst_addresses_array: self.optional_region_address(&build.dst_addresses)?,
            dst_sizes_array: self.optional_region_address(&build.dst_sizes)?,
            src_infos_array: self.optional_region_address(&build.src_infos)?,
            src_infos_count: build
                .src_infos_count
                .map(|slice| self.optional_slice_address(slice))
                .transpose()?
                .unwrap_or(0),
            address_resolution_flags: build.address_resolution_flags,
        };
        unsafe { call(buffer, &info) };
        Ok(())
    }

    fn build_partitioned_acceleration_structures(
        &mut self,
        buffer: vk::CommandBuffer,
        build: &godray_model::vulkan::PartitionedBuild,
    ) -> Result<(), Error> {
        let call = self
            .realm()
            .optional
            .cmd_build_partitioned_acceleration_structures_nv
            .ok_or(Error::MissingExtension(
                "VK_NV_partitioned_acceleration_structure",
            ))?;
        let flags = crate::address::PartitionedAccelerationStructureFlagsNv {
            s_type: crate::address::STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_FLAGS_NV,
            p_next: std::ptr::null(),
            enable_partition_translation: u32::from(build.enable_partition_translation),
        };
        let input = crate::address::PartitionedAccelerationStructureInstancesInputNv {
            s_type:
                crate::address::STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_INSTANCES_INPUT_NV,
            p_next: if build.enable_partition_translation {
                (&flags as *const crate::address::PartitionedAccelerationStructureFlagsNv).cast()
            } else {
                std::ptr::null()
            },
            flags: build.flags,
            instance_count: build.instance_count,
            max_instance_per_partition_count: build.max_instance_per_partition_count,
            partition_count: build.partition_count,
            max_instance_in_global_partition_count: build.max_instance_in_global_partition_count,
        };
        let info = crate::address::BuildPartitionedAccelerationStructureInfoNv {
            s_type: crate::address::STRUCTURE_TYPE_BUILD_PARTITIONED_ACCELERATION_STRUCTURE_INFO_NV,
            p_next: std::ptr::null(),
            input,
            src_acceleration_structure_data: build
                .source
                .map(|slice| self.optional_slice_address(slice))
                .transpose()?
                .unwrap_or(0),
            dst_acceleration_structure_data: self.optional_slice_address(build.destination)?,
            scratch_data: self.optional_slice_address(build.scratch)?,
            src_infos: self.optional_slice_address(build.src_infos)?,
            src_infos_count: self.optional_slice_address(build.src_infos_count)?,
        };
        unsafe { call(buffer, &info) };
        Ok(())
    }

    fn build_acceleration_structure(
        &mut self,
        buffer: vk::CommandBuffer,
        capture: &Capture,
        build: &AccelerationStructureBuild,
    ) -> Result<(), Error> {
        record_acceleration_build(
            &mut self.scene,
            self.federation.realm(self.recording_realm),
            capture,
            buffer,
            build,
            None,
        )
    }

    fn build_micromap(
        &mut self,
        buffer: vk::CommandBuffer,
        build: &godray_model::vulkan::MicromapBuild,
    ) -> Result<(), Error> {
        record_micromap_build(
            &mut self.scene,
            self.federation.realm(self.recording_realm),
            buffer,
            build,
        )
    }

    fn execute_acceleration_build(
        &mut self,
        buffer: vk::CommandBuffer,
        capture: &Capture,
        build: &AccelerationStructureBuild,
        destination: Option<vk::AccelerationStructureKHR>,
    ) -> Result<(), Error> {
        record_acceleration_build(
            &mut self.scene,
            self.federation.realm(self.recording_realm),
            capture,
            buffer,
            build,
            destination,
        )
    }

    fn record_dynamic(
        &self,
        buffer: vk::CommandBuffer,
        state: DynamicState,
        ordinal: u32,
    ) -> Result<(), Error> {
        let states = self.state_override.apply_vulkan_dynamic_states(state);
        let device = &self.realm().device;
        for mut state in states {
            if let Some(variant) = self.variant
                && ordinal >= variant.start
                && ordinal < variant.end
            {
                if variant.kind.suppresses(&state) {
                    continue;
                }
                if let Some(rewritten) = variant.kind.rewrites(&state) {
                    state = rewritten;
                }
            }
            unsafe {
                match state {
                    DynamicState::CullMode(value) => {
                        device.cmd_set_cull_mode(buffer, vk::CullModeFlags::from_raw(value))
                    }
                    DynamicState::FrontFace(value) => {
                        device.cmd_set_front_face(buffer, vk::FrontFace::from_raw(value as i32))
                    }
                    DynamicState::PrimitiveTopology(value) => device.cmd_set_primitive_topology(
                        buffer,
                        vk::PrimitiveTopology::from_raw(value as i32),
                    ),
                    DynamicState::PrimitiveRestartEnable(value) => {
                        device.cmd_set_primitive_restart_enable(buffer, value)
                    }
                    DynamicState::PrimitiveRestartIndex(value) => {
                        let Some(set) = self.realm().optional.set_primitive_restart_index else {
                            return Err(Error::MissingExtension("VK_EXT_primitive_restart_index"));
                        };
                        set(buffer, value);
                    }
                    DynamicState::DepthTestEnable(value) => {
                        device.cmd_set_depth_test_enable(buffer, value)
                    }
                    DynamicState::DepthWriteEnable(value) => {
                        device.cmd_set_depth_write_enable(buffer, value)
                    }
                    DynamicState::DepthCompareOp(value) => device
                        .cmd_set_depth_compare_op(buffer, vk::CompareOp::from_raw(value as i32)),
                    DynamicState::DepthBoundsTestEnable(value) => {
                        device.cmd_set_depth_bounds_test_enable(buffer, value)
                    }
                    DynamicState::DepthBias {
                        constant,
                        clamp,
                        slope,
                    } => device.cmd_set_depth_bias(buffer, constant, clamp, slope),
                    DynamicState::DepthBiasEnable(value) => {
                        device.cmd_set_depth_bias_enable(buffer, value)
                    }
                    DynamicState::StencilTestEnable(value) => {
                        device.cmd_set_stencil_test_enable(buffer, value)
                    }
                    DynamicState::StencilOp {
                        faces,
                        fail_op,
                        pass_op,
                        depth_fail_op,
                        compare_op,
                    } => device.cmd_set_stencil_op(
                        buffer,
                        vk::StencilFaceFlags::from_raw(faces),
                        vk::StencilOp::from_raw(fail_op as i32),
                        vk::StencilOp::from_raw(pass_op as i32),
                        vk::StencilOp::from_raw(depth_fail_op as i32),
                        vk::CompareOp::from_raw(compare_op as i32),
                    ),
                    DynamicState::StencilCompareMask { faces, mask } => device
                        .cmd_set_stencil_compare_mask(
                            buffer,
                            vk::StencilFaceFlags::from_raw(faces),
                            mask,
                        ),
                    DynamicState::StencilWriteMask { faces, mask } => device
                        .cmd_set_stencil_write_mask(
                            buffer,
                            vk::StencilFaceFlags::from_raw(faces),
                            mask,
                        ),
                    DynamicState::StencilReference { faces, reference } => device
                        .cmd_set_stencil_reference(
                            buffer,
                            vk::StencilFaceFlags::from_raw(faces),
                            reference,
                        ),
                    DynamicState::RasterizerDiscardEnable(value) => {
                        let Some(set) = self.realm().optional.set_rasterizer_discard_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic rasterizer discard enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::BlendConstants(values) => {
                        device.cmd_set_blend_constants(buffer, &values)
                    }
                    DynamicState::LogicOp(value) => {
                        let Some(set) = self.realm().optional.set_logic_op else {
                            return Err(Error::UnsupportedCommand("dynamic logic op"));
                        };
                        set(buffer, vk::LogicOp::from_raw(value as i32))
                    }
                    DynamicState::LineWidth(value) => device.cmd_set_line_width(buffer, value),
                    DynamicState::ColorWriteEnable { enables } => {
                        let Some(set) = self.realm().optional.set_color_write_enable else {
                            return Err(Error::UnsupportedCommand("dynamic color write enable"));
                        };
                        let values: Vec<vk::Bool32> = enables
                            .iter()
                            .map(|enable| vk::Bool32::from(*enable != 0))
                            .collect();
                        set(buffer, values.len() as u32, values.as_ptr())
                    }
                    DynamicState::DepthBounds { min, max } => {
                        device.cmd_set_depth_bounds(buffer, min, max)
                    }
                    DynamicState::DepthBias2 {
                        constant,
                        clamp,
                        slope,
                        representation,
                        exact,
                    } => {
                        let Some(set) = self.realm().optional.set_depth_bias2 else {
                            return Err(Error::UnsupportedCommand("dynamic depth bias 2"));
                        };
                        let mut representation_info = vk::DepthBiasRepresentationInfoEXT::default()
                            .depth_bias_representation(vk::DepthBiasRepresentationEXT::from_raw(
                                representation as i32,
                            ))
                            .depth_bias_exact(exact);
                        let info = vk::DepthBiasInfoEXT::default()
                            .depth_bias_constant_factor(constant)
                            .depth_bias_clamp(clamp)
                            .depth_bias_slope_factor(slope)
                            .push_next(&mut representation_info);
                        set(buffer, &info);
                    }
                    DynamicState::AlphaToCoverageEnable(value) => {
                        let Some(set) = self.realm().optional.set_alpha_to_coverage_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic alpha to coverage enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::ColorBlendEnable { first, masks } => {
                        let Some(set) = self.realm().optional.set_color_blend_enable else {
                            return Err(Error::UnsupportedCommand("dynamic color blend enable"));
                        };
                        let enables: Vec<vk::Bool32> = masks
                            .iter()
                            .map(|mask| vk::Bool32::from(*mask != 0))
                            .collect();
                        set(buffer, first, enables.len() as u32, enables.as_ptr());
                    }
                    DynamicState::ColorBlendEquation { first, equations } => {
                        let Some(set) = self.realm().optional.set_color_blend_equation else {
                            return Err(Error::UnsupportedCommand("dynamic color blend equation"));
                        };
                        let values: Vec<vk::ColorBlendEquationEXT> = equations
                            .iter()
                            .map(|equation| {
                                vk::ColorBlendEquationEXT::default()
                                    .src_color_blend_factor(vk::BlendFactor::from_raw(
                                        equation.source_color as i32,
                                    ))
                                    .dst_color_blend_factor(vk::BlendFactor::from_raw(
                                        equation.destination_color as i32,
                                    ))
                                    .color_blend_op(vk::BlendOp::from_raw(equation.color_op as i32))
                                    .src_alpha_blend_factor(vk::BlendFactor::from_raw(
                                        equation.source_alpha as i32,
                                    ))
                                    .dst_alpha_blend_factor(vk::BlendFactor::from_raw(
                                        equation.destination_alpha as i32,
                                    ))
                                    .alpha_blend_op(vk::BlendOp::from_raw(equation.alpha_op as i32))
                            })
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::LogicOpEnable(value) => {
                        let Some(set) = self.realm().optional.set_logic_op_enable else {
                            return Err(Error::UnsupportedCommand("dynamic logic op enable"));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::PatchControlPoints(value) => {
                        let Some(set) = self.realm().optional.set_patch_control_points else {
                            return Err(Error::UnsupportedCommand("dynamic patch control points"));
                        };
                        set(buffer, value);
                    }
                    DynamicState::TessellationDomainOrigin(value) => {
                        let Some(set) = self.realm().optional.set_tessellation_domain_origin else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic tessellation domain origin",
                            ));
                        };
                        set(buffer, vk::TessellationDomainOrigin::from_raw(value as i32));
                    }
                    DynamicState::DepthClipEnable(value) => {
                        let Some(set) = self.realm().optional.set_depth_clip_enable else {
                            return Err(Error::UnsupportedCommand("dynamic depth clip enable"));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::DepthClipNegativeOneToOne(value) => {
                        let Some(set) = self.realm().optional.set_depth_clip_negative_one_to_one
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic depth clip negative one to one",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::LineStipple { factor, pattern } => {
                        let Some(set) = self.realm().optional.set_line_stipple else {
                            return Err(Error::UnsupportedCommand("dynamic line stipple"));
                        };
                        set(buffer, factor, pattern);
                    }
                    DynamicState::SampleLocations {
                        samples,
                        grid,
                        locations,
                    } => {
                        let Some(set) = self.realm().optional.set_sample_locations else {
                            return Err(Error::UnsupportedCommand("dynamic sample locations"));
                        };
                        let entries: Vec<vk::SampleLocationEXT> = locations
                            .iter()
                            .map(|location| {
                                vk::SampleLocationEXT::default().x(location.x).y(location.y)
                            })
                            .collect();
                        let info = vk::SampleLocationsInfoEXT::default()
                            .sample_locations_per_pixel(vk::SampleCountFlags::from_raw(samples))
                            .sample_location_grid_size(vk::Extent2D {
                                width: grid[0],
                                height: grid[1],
                            })
                            .sample_locations(&entries);
                        set(buffer, &info);
                    }
                    DynamicState::RenderingAttachmentLocations(locations) => {
                        let Some(set) = self.realm().optional.set_rendering_attachment_locations
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic rendering attachment locations",
                            ));
                        };
                        let info = vk::RenderingAttachmentLocationInfoKHR::default()
                            .color_attachment_locations(locations.as_slice());
                        set(buffer, &info);
                    }
                    DynamicState::PolygonMode(value) => {
                        let Some(set) = self.realm().optional.set_polygon_mode else {
                            return Err(Error::UnsupportedCommand("dynamic polygon mode"));
                        };
                        set(buffer, vk::PolygonMode::from_raw(value as i32));
                    }
                    DynamicState::RasterizationSamples(value) => {
                        let Some(set) = self.realm().optional.set_rasterization_samples else {
                            return Err(Error::UnsupportedCommand("dynamic rasterization samples"));
                        };
                        set(buffer, vk::SampleCountFlags::from_raw(value));
                    }
                    DynamicState::SampleMask { samples, masks } => {
                        let Some(set) = self.realm().optional.set_sample_mask else {
                            return Err(Error::UnsupportedCommand("dynamic sample mask"));
                        };
                        let needed = samples.div_ceil(32).max(1) as usize;
                        if masks.len() != needed {
                            return Err(Error::UnsupportedCommand("dynamic sample mask count"));
                        }
                        set(
                            buffer,
                            vk::SampleCountFlags::from_raw(samples),
                            masks.as_ptr(),
                        );
                    }
                    DynamicState::ColorWriteMask { first, masks } => {
                        let Some(set) = self.realm().optional.set_color_write_mask else {
                            return Err(Error::UnsupportedCommand("dynamic color write mask"));
                        };
                        let flags: Vec<vk::ColorComponentFlags> = masks
                            .iter()
                            .map(|mask| vk::ColorComponentFlags::from_raw(*mask))
                            .collect();
                        set(buffer, first, flags.len() as u32, flags.as_ptr());
                    }
                    DynamicState::AlphaToOneEnable(value) => {
                        let Some(set) = self.realm().optional.set_alpha_to_one_enable else {
                            return Err(Error::UnsupportedCommand("dynamic alpha to one enable"));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::VertexInput {
                        bindings,
                        attributes,
                    } => {
                        let Some(set) = self.realm().optional.set_vertex_input else {
                            return Err(Error::UnsupportedCommand("dynamic vertex input"));
                        };
                        let binding_values: Vec<vk::VertexInputBindingDescription2EXT> = bindings
                            .iter()
                            .map(|binding| {
                                vk::VertexInputBindingDescription2EXT::default()
                                    .binding(binding.binding)
                                    .stride(binding.stride)
                                    .input_rate(vk::VertexInputRate::from_raw(
                                        binding.input_rate as i32,
                                    ))
                                    .divisor(binding.divisor)
                            })
                            .collect();
                        let attribute_values: Vec<vk::VertexInputAttributeDescription2EXT> =
                            attributes
                                .iter()
                                .map(|attribute| {
                                    vk::VertexInputAttributeDescription2EXT::default()
                                        .location(attribute.location)
                                        .binding(attribute.binding)
                                        .format(vk::Format::from_raw(attribute.format as i32))
                                        .offset(attribute.offset)
                                })
                                .collect();
                        set(
                            buffer,
                            binding_values.len() as u32,
                            binding_values.as_ptr(),
                            attribute_values.len() as u32,
                            attribute_values.as_ptr(),
                        );
                    }
                    DynamicState::ProvokingVertexMode(value) => {
                        let Some(set) = self.realm().optional.set_provoking_vertex_mode else {
                            return Err(Error::UnsupportedCommand("dynamic provoking vertex mode"));
                        };
                        set(buffer, vk::ProvokingVertexModeEXT::from_raw(value as i32));
                    }
                    DynamicState::LineRasterizationMode(value) => {
                        let Some(set) = self.realm().optional.set_line_rasterization_mode else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic line rasterization mode",
                            ));
                        };
                        set(buffer, vk::LineRasterizationModeKHR::from_raw(value as i32));
                    }
                    DynamicState::LineStippleEnable(value) => {
                        let Some(set) = self.realm().optional.set_line_stipple_enable else {
                            return Err(Error::UnsupportedCommand("dynamic line stipple enable"));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::RenderingInputAttachmentIndices {
                        color,
                        depth,
                        stencil,
                    } => {
                        let Some(set) =
                            self.realm().optional.set_rendering_input_attachment_indices
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic rendering input attachment indices",
                            ));
                        };
                        let mut info = vk::RenderingInputAttachmentIndexInfoKHR::default()
                            .color_attachment_input_indices(color.as_slice());
                        if let Some(depth) = depth.as_ref() {
                            info = info.depth_input_attachment_index(depth);
                        }
                        if let Some(stencil) = stencil.as_ref() {
                            info = info.stencil_input_attachment_index(stencil);
                        }
                        set(buffer, &info);
                    }
                    DynamicState::DepthClampEnable(value) => {
                        let Some(set) = self.realm().optional.set_depth_clamp_enable else {
                            return Err(Error::UnsupportedCommand("dynamic depth clamp enable"));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::RasterizationStream(value) => {
                        let Some(set) = self.realm().optional.set_rasterization_stream else {
                            return Err(Error::UnsupportedCommand("dynamic rasterization stream"));
                        };
                        set(buffer, value);
                    }
                    DynamicState::ConservativeRasterizationMode(value) => {
                        let Some(set) = self.realm().optional.set_conservative_rasterization_mode
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic conservative rasterization mode",
                            ));
                        };
                        set(
                            buffer,
                            vk::ConservativeRasterizationModeEXT::from_raw(value as i32),
                        );
                    }
                    DynamicState::ExtraPrimitiveOverestimationSize(value) => {
                        let Some(set) = self
                            .realm()
                            .optional
                            .set_extra_primitive_overestimation_size
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic extra primitive overestimation size",
                            ));
                        };
                        set(buffer, value);
                    }
                    DynamicState::SampleLocationsEnable(value) => {
                        let Some(set) = self.realm().optional.set_sample_locations_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic sample locations enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::ColorBlendAdvanced { first, states } => {
                        let Some(set) = self.realm().optional.set_color_blend_advanced else {
                            return Err(Error::UnsupportedCommand("dynamic color blend advanced"));
                        };
                        let values: Vec<vk::ColorBlendAdvancedEXT> = states
                            .iter()
                            .map(|state| {
                                vk::ColorBlendAdvancedEXT::default()
                                    .advanced_blend_op(vk::BlendOp::from_raw(
                                        state.advanced_blend_op as i32,
                                    ))
                                    .blend_overlap(vk::BlendOverlapEXT::from_raw(
                                        state.blend_overlap as i32,
                                    ))
                                    .src_premultiplied(state.src_premultiplied)
                                    .dst_premultiplied(state.dst_premultiplied)
                                    .clamp_results(state.clamp_results)
                            })
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::FragmentShadingRate {
                        extent,
                        combiner_ops,
                    } => {
                        let Some(set) = self.realm().optional.set_fragment_shading_rate else {
                            return Err(Error::MissingExtension(
                                "VK_KHR_fragment_shading_rate, which the capture sets a fragment shading rate with",
                            ));
                        };
                        let size = vk::Extent2D {
                            width: extent[0],
                            height: extent[1],
                        };
                        let ops = [
                            vk::FragmentShadingRateCombinerOpKHR::from_raw(combiner_ops[0] as i32),
                            vk::FragmentShadingRateCombinerOpKHR::from_raw(combiner_ops[1] as i32),
                        ];
                        set(buffer, &size, &ops);
                    }
                    DynamicState::DiscardRectangle { first, rectangles } => {
                        let Some(set) = self.realm().optional.set_discard_rectangle else {
                            return Err(Error::UnsupportedCommand("dynamic discard rectangle"));
                        };
                        let values: Vec<vk::Rect2D> = rectangles.iter().map(scissor).collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::DiscardRectangleEnable(value) => {
                        let Some(set) = self.realm().optional.set_discard_rectangle_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic discard rectangle enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::DiscardRectangleMode(value) => {
                        let Some(set) = self.realm().optional.set_discard_rectangle_mode else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic discard rectangle mode",
                            ));
                        };
                        set(buffer, vk::DiscardRectangleModeEXT::from_raw(value as i32));
                    }
                    DynamicState::ExclusiveScissor { first, rectangles } => {
                        let Some(set) = self.realm().optional.set_exclusive_scissor else {
                            return Err(Error::UnsupportedCommand("dynamic exclusive scissor"));
                        };
                        let values: Vec<vk::Rect2D> = rectangles.iter().map(scissor).collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::ExclusiveScissorEnable { first, enables } => {
                        let Some(set) = self.realm().optional.set_exclusive_scissor_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic exclusive scissor enable",
                            ));
                        };
                        let values: Vec<vk::Bool32> = enables
                            .iter()
                            .map(|enable| vk::Bool32::from(*enable != 0))
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::ViewportWScaling { first, scalings } => {
                        let Some(set) = self.realm().optional.set_viewport_w_scaling else {
                            return Err(Error::UnsupportedCommand("dynamic viewport w scaling"));
                        };
                        let values: Vec<vk::ViewportWScalingNV> = scalings
                            .iter()
                            .map(|scaling| vk::ViewportWScalingNV {
                                xcoeff: scaling.xcoeff,
                                ycoeff: scaling.ycoeff,
                            })
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::ViewportWScalingEnable(value) => {
                        let Some(set) = self.realm().optional.set_viewport_w_scaling_enable else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic viewport w scaling enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::CoarseSampleOrder {
                        order_type,
                        customs,
                    } => {
                        let Some(set) = self.realm().optional.set_coarse_sample_order else {
                            return Err(Error::UnsupportedCommand("dynamic coarse sample order"));
                        };
                        let locations: Vec<Vec<vk::CoarseSampleLocationNV>> = customs
                            .iter()
                            .map(|custom| {
                                custom
                                    .locations
                                    .iter()
                                    .map(|location| vk::CoarseSampleLocationNV {
                                        pixel_x: location.pixel_x,
                                        pixel_y: location.pixel_y,
                                        sample: location.sample,
                                    })
                                    .collect()
                            })
                            .collect();
                        let values: Vec<vk::CoarseSampleOrderCustomNV<'_>> = customs
                            .iter()
                            .zip(locations.iter())
                            .map(|(custom, locations)| vk::CoarseSampleOrderCustomNV {
                                shading_rate: vk::ShadingRatePaletteEntryNV::from_raw(
                                    custom.shading_rate as i32,
                                ),
                                sample_count: custom.sample_count,
                                sample_location_count: locations.len() as u32,
                                p_sample_locations: locations.as_ptr(),
                                _marker: std::marker::PhantomData,
                            })
                            .collect();
                        set(
                            buffer,
                            vk::CoarseSampleOrderTypeNV::from_raw(order_type as i32),
                            values.len() as u32,
                            values.as_ptr(),
                        );
                    }
                    DynamicState::CoverageModulationTable(table) => {
                        let Some(set) = self.realm().optional.set_coverage_modulation_table else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic coverage modulation table",
                            ));
                        };
                        set(buffer, table.len() as u32, table.as_ptr());
                    }
                    DynamicState::CoverageModulationMode(value) => {
                        let Some(set) = self.realm().optional.set_coverage_modulation_mode else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic coverage modulation mode",
                            ));
                        };
                        set(buffer, vk::CoverageModulationModeNV::from_raw(value as i32));
                    }
                    DynamicState::CoverageModulationTableEnable(value) => {
                        let Some(set) = self.realm().optional.set_coverage_modulation_table_enable
                        else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic coverage modulation table enable",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::CoverageReductionMode(value) => {
                        let Some(set) = self.realm().optional.set_coverage_reduction_mode else {
                            return Err(Error::UnsupportedCommand(
                                "dynamic coverage reduction mode",
                            ));
                        };
                        set(buffer, vk::CoverageReductionModeNV::from_raw(value as i32));
                    }
                    DynamicState::DepthClampRange { mode, range } => {
                        let Some(set) = self.realm().optional.set_depth_clamp_range else {
                            return Err(Error::MissingExtension(
                                "VK_EXT_depth_clamp_control, which the capture sets a depth clamp range with",
                            ));
                        };
                        let range = range.map(|range| crate::address::DepthClampRange {
                            min: range[0],
                            max: range[1],
                        });
                        let pointer = range
                            .as_ref()
                            .map_or(std::ptr::null(), |range| range as *const _);
                        set(buffer, mode as i32, pointer);
                    }
                    DynamicState::ViewportSwizzle { first, swizzles } => {
                        let Some(set) = self.realm().optional.set_viewport_swizzle else {
                            return Err(Error::MissingExtension(
                                "VK_NV_viewport_swizzle, which the capture sets a viewport swizzle with",
                            ));
                        };
                        let values: Vec<vk::ViewportSwizzleNV> = swizzles
                            .iter()
                            .map(|swizzle| vk::ViewportSwizzleNV {
                                x: vk::ViewportCoordinateSwizzleNV::from_raw(swizzle.x as i32),
                                y: vk::ViewportCoordinateSwizzleNV::from_raw(swizzle.y as i32),
                                z: vk::ViewportCoordinateSwizzleNV::from_raw(swizzle.z as i32),
                                w: vk::ViewportCoordinateSwizzleNV::from_raw(swizzle.w as i32),
                            })
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::CoverageToColorEnable(value) => {
                        let Some(set) = self.realm().optional.set_coverage_to_color_enable else {
                            return Err(Error::MissingExtension(
                                "VK_NV_fragment_coverage_to_color, which the capture enables coverage to color with",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::CoverageToColorLocation(value) => {
                        let Some(set) = self.realm().optional.set_coverage_to_color_location else {
                            return Err(Error::MissingExtension(
                                "VK_NV_fragment_coverage_to_color, which the capture locates coverage to color with",
                            ));
                        };
                        set(buffer, value);
                    }
                    DynamicState::ShadingRateImageEnable(value) => {
                        let Some(set) = self.realm().optional.set_shading_rate_image_enable else {
                            return Err(Error::MissingExtension(
                                "VK_NV_shading_rate_image, which the capture enables a shading rate image with",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::ViewportShadingRatePalette { first, palettes } => {
                        let Some(set) = self.realm().optional.set_viewport_shading_rate_palette
                        else {
                            return Err(Error::MissingExtension(
                                "VK_NV_shading_rate_image, which the capture sets a shading rate palette with",
                            ));
                        };
                        let entries: Vec<Vec<vk::ShadingRatePaletteEntryNV>> = palettes
                            .iter()
                            .map(|palette| {
                                palette
                                    .entries
                                    .iter()
                                    .map(|entry| {
                                        vk::ShadingRatePaletteEntryNV::from_raw(*entry as i32)
                                    })
                                    .collect()
                            })
                            .collect();
                        let values: Vec<vk::ShadingRatePaletteNV<'_>> = entries
                            .iter()
                            .map(|entries| vk::ShadingRatePaletteNV {
                                shading_rate_palette_entry_count: entries.len() as u32,
                                p_shading_rate_palette_entries: entries.as_ptr(),
                                _marker: std::marker::PhantomData,
                            })
                            .collect();
                        set(buffer, first, values.len() as u32, values.as_ptr());
                    }
                    DynamicState::FragmentShadingRateEnum { rate, combiner_ops } => {
                        let Some(set) = self.realm().optional.set_fragment_shading_rate_enum else {
                            return Err(Error::MissingExtension(
                                "VK_NV_fragment_shading_rate_enums, which the capture sets a fragment shading rate enum with",
                            ));
                        };
                        let ops = [
                            vk::FragmentShadingRateCombinerOpKHR::from_raw(combiner_ops[0] as i32),
                            vk::FragmentShadingRateCombinerOpKHR::from_raw(combiner_ops[1] as i32),
                        ];
                        set(
                            buffer,
                            vk::FragmentShadingRateNV::from_raw(rate as i32),
                            &ops,
                        );
                    }
                    DynamicState::RepresentativeFragmentTestEnable(value) => {
                        let Some(set) = self
                            .realm()
                            .optional
                            .set_representative_fragment_test_enable
                        else {
                            return Err(Error::MissingExtension(
                                "VK_NV_representative_fragment_test, which the capture enables a representative fragment test with",
                            ));
                        };
                        set(buffer, vk::Bool32::from(value));
                    }
                    DynamicState::AttachmentFeedbackLoopEnable(value) => {
                        let Some(set) = self.realm().optional.set_attachment_feedback_loop_enable
                        else {
                            return Err(Error::MissingExtension(
                                "VK_EXT_attachment_feedback_loop_dynamic_state, which the capture sets a feedback loop mask with",
                            ));
                        };
                        set(buffer, value);
                    }
                    DynamicState::ComputeOccupancyPriority {
                        priority,
                        throttling,
                    } => {
                        let Some(set) = self.realm().optional.set_compute_occupancy_priority else {
                            return Err(Error::MissingExtension(
                                "VK_NV_compute_occupancy_priority, which the capture sets compute occupancy priority with",
                            ));
                        };
                        let parameters = crate::context::ComputeOccupancyPriorityParameters {
                            s_type: 1_000_645_000,
                            p_next: std::ptr::null(),
                            occupancy_priority: priority,
                            occupancy_throttling: throttling,
                        };
                        set(buffer, &parameters);
                    }
                    DynamicState::DispatchParameters {
                        work_group_batch_size,
                        max_queued_work_group_batches,
                        max_warps_per_shader_core,
                    } => {
                        let Some(set) = self.realm().optional.set_dispatch_parameters else {
                            return Err(Error::MissingExtension(
                                "VK_ARM_scheduling_controls, which the capture sets dispatch parameters with",
                            ));
                        };
                        let parameters = crate::context::DispatchParameters {
                            s_type: 1_000_417_003,
                            p_next: std::ptr::null(),
                            work_group_batch_size,
                            max_queued_work_group_batches,
                            max_warps_per_shader_core,
                        };
                        set(buffer, &parameters);
                    }
                }
            }
        }
        Ok(())
    }

    fn collect_binding_layout_requests(
        &self,
        bindings: &[DescriptorBindingContent],
        attachments: &BTreeSet<ObjectId>,
        requests: &mut Vec<(ObjectId, SubresourceRange, u32)>,
    ) {
        for binding in bindings {
            if let DescriptorContent::Image { view, layout, .. } = &binding.content
                && let Some((image, range)) = self.view_layout(*view)
                && !attachments.contains(&image)
            {
                requests.push((image, range, *layout));
            }
        }
    }

    fn descend_rendering_commands(
        &self,
        capture: &Capture,
        recording: u32,
        attachments: &BTreeSet<ObjectId>,
        visited: &mut BTreeSet<u32>,
        requests: &mut Vec<(ObjectId, SubresourceRange, u32)>,
    ) -> Result<(), Error> {
        if !visited.insert(recording) {
            return Ok(());
        }
        let mut stream = capture.command_stream(recording)?;
        while let Some(command) = stream.next_command() {
            let command = command?;
            match command.as_ref() {
                Command::BindDescriptorSets { sets, .. } => {
                    for set in sets {
                        if let Some(bindings) =
                            capture.descriptor_bindings(*set, self.descriptor_sequence)
                        {
                            self.collect_binding_layout_requests(bindings, attachments, requests);
                        }
                    }
                }
                Command::PushDescriptorSet { bindings, .. } => {
                    self.collect_binding_layout_requests(bindings, attachments, requests);
                }
                Command::SetDescriptorBufferOffsets { sets, .. } => {
                    for set in sets {
                        if let Some(content) = capture.descriptor_buffer_bindings(
                            set.buffer,
                            set.offset,
                            set.layout,
                            self.descriptor_sequence,
                        ) {
                            self.collect_binding_layout_requests(
                                &content.bindings,
                                attachments,
                                requests,
                            );
                        }
                    }
                }
                Command::ExecuteCommands { command_buffers } => {
                    for entry in command_buffers {
                        self.descend_rendering_commands(
                            capture,
                            entry.recording,
                            attachments,
                            visited,
                            requests,
                        )?;
                    }
                }
                _ => {}
            }
        }
        visited.remove(&recording);
        Ok(())
    }

    fn prepare_dynamic_rendering_layouts(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        recording: u32,
        position: u32,
        command: &Command,
    ) -> Result<(), Error> {
        let Command::BeginRendering {
            flags,
            colors,
            depth,
            stencil,
            ..
        } = command
        else {
            unreachable!("dynamic rendering layout preparation requires a begin rendering command");
        };
        let flags = vk::RenderingFlags::from_raw(*flags);
        let mut attachments = BTreeSet::new();
        for view in colors
            .iter()
            .chain(depth.iter())
            .chain(stencil.iter())
            .flat_map(|attachment| [Some(attachment.view), attachment.resolve_view])
            .flatten()
        {
            if let Some((image, _)) = self.view_layout(view) {
                attachments.insert(image);
            }
        }
        let mut requests = Vec::new();
        let mut visited = BTreeSet::new();
        visited.insert(recording);
        let mut stream = capture.command_stream(recording)?;
        stream.skip(position.saturating_add(1));
        let mut depth = 1i32;
        let mut suspended = flags.contains(vk::RenderingFlags::SUSPENDING);
        while let Some(command) = stream.next_command() {
            let command = command?;
            match command.as_ref() {
                Command::BeginRendering { .. } => depth += 1,
                Command::EndRendering { .. } => {
                    depth -= 1;
                    if depth == 0 {
                        if suspended {
                            suspended = false;
                        } else {
                            break;
                        }
                    }
                }
                Command::BindDescriptorSets { sets, .. } if depth > 0 => {
                    for set in sets {
                        if let Some(bindings) =
                            capture.descriptor_bindings(*set, self.descriptor_sequence)
                        {
                            self.collect_binding_layout_requests(
                                bindings,
                                &attachments,
                                &mut requests,
                            );
                        }
                    }
                }
                Command::PushDescriptorSet { bindings, .. } if depth > 0 => {
                    self.collect_binding_layout_requests(bindings, &attachments, &mut requests);
                }
                Command::SetDescriptorBufferOffsets { sets, .. } if depth > 0 => {
                    for set in sets {
                        if let Some(content) = capture.descriptor_buffer_bindings(
                            set.buffer,
                            set.offset,
                            set.layout,
                            self.descriptor_sequence,
                        ) {
                            self.collect_binding_layout_requests(
                                &content.bindings,
                                &attachments,
                                &mut requests,
                            );
                        }
                    }
                }
                Command::ExecuteCommands { command_buffers } if depth > 0 => {
                    for entry in command_buffers {
                        self.descend_rendering_commands(
                            capture,
                            entry.recording,
                            &attachments,
                            &mut visited,
                            &mut requests,
                        )?;
                    }
                }
                _ => {}
            }
        }
        let mut applied = BTreeSet::new();
        for (image, range, layout) in requests {
            if !applied.insert((image, range, layout)) || self.active_pass_attachment(image) {
                continue;
            }
            self.ensure_image_layout(buffer, image, &range, layout)?;
        }
        Ok(())
    }

    fn ensure_descriptor_layouts(
        &mut self,
        capture: &Capture,
        buffer: vk::CommandBuffer,
        sets: &[ObjectId],
    ) -> Result<(), Error> {
        let mut layouts = Vec::new();
        for set in sets {
            let Some(bindings) = capture.descriptor_bindings(*set, self.descriptor_sequence) else {
                continue;
            };
            for binding in bindings {
                if let godray_model::vulkan::DescriptorContent::Image { view, layout, .. } =
                    &binding.content
                    && let Some((image, range)) = self.view_layout(*view)
                    && !self.active_pass_attachment(image)
                {
                    layouts.push((image, range, *layout));
                }
            }
        }
        for (image, range, layout) in layouts {
            self.ensure_image_layout(buffer, image, &range, layout)?;
        }
        Ok(())
    }

    fn transform_feedback_counters(
        &self,
        counters: &[godray_model::vulkan::TransformFeedbackCounter],
    ) -> Result<(Vec<vk::Buffer>, Vec<vk::DeviceSize>), Error> {
        let mut handles = Vec::with_capacity(counters.len());
        let mut offsets = Vec::with_capacity(counters.len());
        for counter in counters {
            handles.push(match counter.buffer.is_none() {
                true => vk::Buffer::null(),
                false => self.scene.buffer(counter.buffer)?,
            });
            offsets.push(counter.offset);
        }
        Ok((handles, offsets))
    }

    fn ensure_binding_layouts(
        &mut self,
        buffer: vk::CommandBuffer,
        bindings: &[DescriptorBindingContent],
    ) -> Result<(), Error> {
        let mut layouts = Vec::new();
        for binding in bindings {
            if let godray_model::vulkan::DescriptorContent::Image { view, layout, .. } =
                &binding.content
                && let Some((image, range)) = self.view_layout(*view)
                && !self.active_pass_attachment(image)
            {
                layouts.push((image, range, *layout));
            }
        }
        for (image, range, layout) in layouts {
            self.ensure_image_layout(buffer, image, &range, layout)?;
        }
        Ok(())
    }

    fn ensure_rendering_attachment(
        &mut self,
        buffer: vk::CommandBuffer,
        attachment: &Attachment,
    ) -> Result<(), Error> {
        if let Some((image, range)) = self.view_layout(attachment.view) {
            self.ensure_image_layout(buffer, image, &range, attachment.layout)?;
        }
        if let Some(resolve) = attachment.resolve_view
            && let Some((image, range)) = self.view_layout(resolve)
        {
            self.ensure_image_layout(
                buffer,
                image,
                &range,
                if attachment.resolve_layout == 0 {
                    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL.as_raw() as u32
                } else {
                    attachment.resolve_layout
                },
            )?;
        }
        Ok(())
    }

    fn rendering_attachment(
        &self,
        attachment: &Attachment,
    ) -> Result<vk::RenderingAttachmentInfo<'_>, Error> {
        let view = if attachment.view.is_none() {
            vk::ImageView::null()
        } else {
            *self
                .scene
                .views
                .get(&attachment.view)
                .ok_or(Error::MissingObject(attachment.view.raw()))?
        };
        let resolve = match attachment.resolve_view {
            Some(view) if !view.is_none() => *self
                .scene
                .views
                .get(&view)
                .ok_or(Error::MissingObject(view.raw()))?,
            _ => vk::ImageView::null(),
        };
        Ok(vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(image_layout(attachment.layout))
            .resolve_image_view(resolve)
            .resolve_image_layout(if attachment.resolve_layout == 0 {
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
            } else {
                image_layout(attachment.resolve_layout)
            })
            .resolve_mode(vk::ResolveModeFlags::from_raw(attachment.resolve_mode))
            .load_op(vk::AttachmentLoadOp::from_raw(attachment.load_op as i32))
            .store_op(vk::AttachmentStoreOp::from_raw(attachment.store_op as i32))
            .clear_value(raw_clear(attachment.clear)))
    }

    fn view_layout(&self, view: ObjectId) -> Option<(ObjectId, SubresourceRange)> {
        self.scene.view_range(view)
    }

    fn subresource_layout_range(
        layers: &godray_model::vulkan::SubresourceLayers,
    ) -> SubresourceRange {
        SubresourceRange {
            aspect: layers.aspect,
            base_mip_level: layers.mip_level,
            level_count: 1,
            base_array_layer: layers.base_array_layer,
            layer_count: layers.layer_count,
        }
    }

    fn enter_subpass_layouts(
        &mut self,
        capture: &Capture,
        render_pass: ObjectId,
        views: &[ObjectId],
        subpass: u32,
    ) {
        let Some(pass) = capture.render_pass(render_pass) else {
            return;
        };
        let Some(subpass) = pass.subpasses.get(subpass as usize) else {
            return;
        };
        let references = subpass
            .input
            .iter()
            .chain(subpass.colors.iter())
            .chain(subpass.depth_stencil.iter())
            .chain(subpass.resolves.iter());
        for reference in references {
            if reference.attachment == u32::MAX {
                continue;
            }
            let Some(view) = views.get(reference.attachment as usize) else {
                continue;
            };
            let Some((image, mut range)) = self.scene.view_range(*view) else {
                continue;
            };
            if reference.aspect != 0 {
                range.aspect &= reference.aspect;
            }
            self.scene.set_layout(image, &range, reference.layout);
        }
    }

    fn active_pass_attachment(&self, image: ObjectId) -> bool {
        self.active_attachments.contains(&image)
    }

    fn record_compaction(
        &mut self,
        buffer: vk::CommandBuffer,
        capture: &Capture,
        source: ObjectId,
        destination: ObjectId,
    ) -> Result<(), Error> {
        let Some(build) = self.builds.get(&source).cloned() else {
            return Err(Error::UnsupportedCommand(
                "compacted acceleration structure copy without a captured build",
            ));
        };
        let kind = vk::AccelerationStructureTypeKHR::from_raw(
            crate::acceleration::build_acceleration_structure_kind(&build) as i32,
        );
        let (geometries, counts) = (
            self.scene.build_geometry_infos(&build.geometries)?,
            build.max_primitive_counts(),
        );
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(kind)
            .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
                build.flags,
            ))
            .geometries(&geometries);
        let sizes = acceleration_structure_sizes(self.realm(), kind, &info, &counts);
        let temporary = self.scene.temporary_acceleration_structure(
            self.federation.realm(self.recording_realm),
            self.recording_realm,
            kind,
            sizes.acceleration_structure_size.max(1),
        )?;
        self.execute_acceleration_build(buffer, capture, &build, Some(temporary))?;
        let destination = self.scene.acceleration_structure(destination)?.handle;
        let copy = vk::CopyAccelerationStructureInfoKHR::default()
            .src(temporary)
            .dst(destination)
            .mode(vk::CopyAccelerationStructureModeKHR::COMPACT);
        unsafe {
            self.realm()
                .acceleration
                .cmd_copy_acceleration_structure(buffer, &copy)
        };
        Ok(())
    }

    fn ensure_image_layout(
        &mut self,
        buffer: vk::CommandBuffer,
        image: ObjectId,
        range: &SubresourceRange,
        layout: u32,
    ) -> Result<(), Error> {
        if self.active_pass_attachment(image) {
            let held = self
                .scene
                .layouts
                .get(&image)
                .map(|layouts| {
                    layouts
                        .runs(
                            range.aspect,
                            range.base_mip_level,
                            range.level_count,
                            range.base_array_layer,
                            range.layer_count,
                        )
                        .iter()
                        .all(|entry| entry.layout == layout)
                })
                .unwrap_or(false);
            if held {
                return Ok(());
            }
            return Err(Error::AttachmentLayout {
                image: image.raw(),
                layout,
            });
        }
        if self.in_rendering {
            let held = self
                .scene
                .layouts
                .get(&image)
                .map(|layouts| {
                    layouts
                        .runs(
                            range.aspect,
                            range.base_mip_level,
                            range.level_count,
                            range.base_array_layer,
                            range.layer_count,
                        )
                        .iter()
                        .all(|entry| entry.layout == layout)
                })
                .unwrap_or(false);
            if held {
                return Ok(());
            }
            return Err(Error::RenderingLayout {
                image: image.raw(),
                layout,
            });
        }
        self.scene.ensure_layout(
            &self.federation.realm(self.recording_realm).device,
            buffer,
            image,
            range,
            layout,
        )
    }

    fn ensure_attachment_layouts(
        &mut self,
        buffer: vk::CommandBuffer,
        image: ObjectId,
        range: &SubresourceRange,
        color_or_depth: u32,
        stencil: Option<u32>,
    ) -> Result<(), Error> {
        let (stencil_range, depth_range) = match stencil {
            Some(_) => (
                SubresourceRange {
                    aspect: aspect_flag(godray_image::ImageAspect::Stencil),
                    ..*range
                },
                SubresourceRange {
                    aspect: aspect_flag(godray_image::ImageAspect::Depth),
                    ..*range
                },
            ),
            None => (*range, *range),
        };
        self.ensure_image_layout(buffer, image, &depth_range, color_or_depth)?;
        if let Some(stencil) = stencil {
            self.ensure_image_layout(buffer, image, &stencil_range, stencil)?;
        }
        Ok(())
    }

    fn finish_render_pass_layouts(
        &mut self,
        capture: &Capture,
        render_pass: ObjectId,
        views: &[ObjectId],
    ) -> Result<(), Error> {
        let Some(render_pass_object) = capture.render_pass(render_pass) else {
            return Ok(());
        };
        for (index, view) in views.iter().enumerate() {
            let Some(attachment) = render_pass_object.attachments.get(index) else {
                continue;
            };
            let Some((image, range)) = self.scene.view_range(*view) else {
                continue;
            };
            self.scene.set_render_pass_layout(
                image,
                &range,
                attachment.final_layout,
                attachment.stencil_final_layout,
                self.federation
                    .realm(self.scene.owner(image)?)
                    .separate_depth_stencil_layouts,
            );
        }
        Ok(())
    }

    fn record_barrier(
        &mut self,
        buffer: vk::CommandBuffer,
        dependency_flags: u32,
        memory_barriers: &[MemoryBarrier],
        buffer_barriers: &[BufferBarrier],
        image_barriers: &[ImageBarrier],
        tensor_barriers: &[godray_model::vulkan::TensorBarrier],
        sync2: bool,
    ) -> Result<(), Error> {
        let mut updates = Vec::new();
        let barriers = self.dependency_barriers(
            memory_barriers,
            buffer_barriers,
            image_barriers,
            tensor_barriers,
            &mut updates,
        )?;
        if sync2 {
            let info = barriers.info(dependency_flags);
            unsafe { self.realm().device.cmd_pipeline_barrier2(buffer, &info) };
        } else {
            for legacy in barriers.legacy(dependency_flags)? {
                unsafe {
                    self.realm().device.cmd_pipeline_barrier(
                        buffer,
                        legacy.source,
                        legacy.destination,
                        legacy.flags,
                        &legacy.memory,
                        &legacy.buffers,
                        &legacy.images,
                    )
                };
            }
        }
        for (image, range, layout) in updates {
            self.scene.apply_layout(image, &range, layout);
        }
        Ok(())
    }

    fn dependency_barriers(
        &self,
        memory_barriers: &[MemoryBarrier],
        buffer_barriers: &[BufferBarrier],
        image_barriers: &[ImageBarrier],
        tensor_barriers: &[godray_model::vulkan::TensorBarrier],
        updates: &mut Vec<(ObjectId, SubresourceRange, u32)>,
    ) -> Result<DependencyBarriers, Error> {
        let mut memory_pending: Vec<Option<(u64, u64)>> = Vec::with_capacity(memory_barriers.len());
        let mut memories: Vec<vk::MemoryBarrier2<'static>> = Vec::new();
        for barrier in memory_barriers {
            let entry = vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.source_stage))
                .src_access_mask(vk::AccessFlags2::from_raw(barrier.source_access))
                .dst_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.destination_stage))
                .dst_access_mask(vk::AccessFlags2::from_raw(barrier.destination_access));
            memory_pending.push(access3_pending(
                barrier.source_access_3,
                barrier.destination_access_3,
            ));
            memories.push(entry);
        }
        let mut buffer_pending: Vec<Option<(u64, u64)>> = Vec::with_capacity(buffer_barriers.len());
        let mut buffers: Vec<vk::BufferMemoryBarrier2<'static>> = Vec::new();
        for barrier in buffer_barriers {
            let Some(id) = barrier.buffer else {
                continue;
            };
            let handle = self.scene.buffer(id)?;
            let concurrent = self.scene.sharing_is_concurrent(id);
            let entry = vk::BufferMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.source_stage))
                .src_access_mask(vk::AccessFlags2::from_raw(barrier.source_access))
                .dst_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.destination_stage))
                .dst_access_mask(vk::AccessFlags2::from_raw(barrier.destination_access))
                .src_queue_family_index(if concurrent {
                    vk::QUEUE_FAMILY_IGNORED
                } else {
                    barrier.source_queue_family
                })
                .dst_queue_family_index(if concurrent {
                    vk::QUEUE_FAMILY_IGNORED
                } else {
                    barrier.destination_queue_family
                })
                .buffer(handle)
                .offset(barrier.offset)
                .size(if barrier.size == 0 {
                    vk::WHOLE_SIZE
                } else {
                    barrier.size
                });
            buffer_pending.push(access3_pending(
                barrier.source_access_3,
                barrier.destination_access_3,
            ));
            buffers.push(entry);
        }
        let mut image_pending: Vec<Option<(u64, u64)>> = Vec::with_capacity(image_barriers.len());
        let mut images: Vec<vk::ImageMemoryBarrier2<'static>> = Vec::new();
        for barrier in image_barriers {
            let Some(image) = barrier.image else {
                continue;
            };
            let range = self.scene.native_range(image, &barrier.range);
            let concurrent = self.scene.sharing_is_concurrent(image);
            let runs = self
                .scene
                .layouts
                .get(&image)
                .map(|layouts| {
                    layouts.runs(
                        barrier.range.aspect,
                        barrier.range.base_mip_level,
                        barrier.range.level_count,
                        barrier.range.base_array_layer,
                        barrier.range.layer_count,
                    )
                })
                .unwrap_or_default();
            let recorded_old = self.recorded_image_layout(barrier.old_layout);
            if runs.is_empty() {
                let entry = self.image_barrier(barrier, &range, recorded_old, concurrent)?;
                image_pending.push(access3_pending(
                    barrier.source_access_3,
                    barrier.destination_access_3,
                ));
                images.push(entry);
                updates.push((image, barrier.range, barrier.new_layout));
                continue;
            }
            let transitions: Vec<godray_model::vulkan::LayoutTransition> = runs
                .iter()
                .map(|run| godray_model::vulkan::LayoutTransition {
                    range: run.range,
                    from: run.layout,
                })
                .collect();
            let transitions = match godray_model::vulkan::single_aspect_layout(barrier.new_layout) {
                Some(_) => transitions,
                None => godray_model::vulkan::merge_depth_stencil(transitions),
            };
            for transition in transitions {
                let entry = self.image_barrier(
                    barrier,
                    &transition.range,
                    image_layout(transition.from),
                    concurrent,
                )?;
                image_pending.push(access3_pending(
                    barrier.source_access_3,
                    barrier.destination_access_3,
                ));
                images.push(entry);
                updates.push((image, transition.range, barrier.new_layout));
            }
        }
        let memory_access3 = attach_access3(&mut memories, &memory_pending, |barrier| {
            &mut barrier.p_next
        });
        let buffer_access3 =
            attach_access3(&mut buffers, &buffer_pending, |barrier| &mut barrier.p_next);
        let image_access3 =
            attach_access3(&mut images, &image_pending, |barrier| &mut barrier.p_next);
        let mut raw_tensors = Vec::with_capacity(tensor_barriers.len());
        for barrier in tensor_barriers {
            let Some(tensor) = barrier.tensor else {
                continue;
            };
            let handle = self.scene.tensor(tensor)?;
            raw_tensors.push(godray_model::vulkan::tensor::TensorMemoryBarrierArm {
                s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_MEMORY_BARRIER_ARM,
                p_next: std::ptr::null(),
                src_stage_mask: barrier.source_stage,
                src_access_mask: barrier.source_access,
                dst_stage_mask: barrier.destination_stage,
                dst_access_mask: barrier.destination_access,
                src_queue_family_index: barrier.source_queue_family,
                dst_queue_family_index: barrier.destination_queue_family,
                tensor: handle,
            });
        }
        let tensor_dependency = godray_model::vulkan::tensor::TensorDependencyInfoArm {
            s_type: godray_model::vulkan::tensor::STRUCTURE_TYPE_TENSOR_DEPENDENCY_INFO_ARM,
            p_next: std::ptr::null(),
            tensor_memory_barrier_count: raw_tensors.len() as u32,
            p_tensor_memory_barriers: if raw_tensors.is_empty() {
                std::ptr::null()
            } else {
                raw_tensors.as_ptr()
            },
        };
        Ok(DependencyBarriers {
            memory: memories,
            buffers,
            images,
            memory_access3,
            buffer_access3,
            image_access3,
            tensor_barriers: raw_tensors,
            tensor_dependency,
        })
    }

    fn recorded_image_layout(&self, raw: u32) -> vk::ImageLayout {
        if raw == godray_model::vulkan::layout::ZERO_INITIALIZED_LAYOUT_EXT
            && !self
                .realm()
                .has_extension("VK_EXT_zero_initialize_device_memory")
        {
            vk::ImageLayout::UNDEFINED
        } else {
            image_layout(raw)
        }
    }

    fn image_barrier(
        &self,
        barrier: &ImageBarrier,
        range: &SubresourceRange,
        old_layout: vk::ImageLayout,
        concurrent: bool,
    ) -> Result<vk::ImageMemoryBarrier2<'static>, Error> {
        let image = barrier.image.ok_or(Error::MissingObject(0))?;
        let handle = self.scene.image(image)?;
        Ok(vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.source_stage))
            .src_access_mask(vk::AccessFlags2::from_raw(barrier.source_access))
            .dst_stage_mask(vk::PipelineStageFlags2::from_raw(barrier.destination_stage))
            .dst_access_mask(vk::AccessFlags2::from_raw(barrier.destination_access))
            .old_layout(old_layout)
            .new_layout(image_layout(barrier.new_layout))
            .src_queue_family_index(if concurrent {
                vk::QUEUE_FAMILY_IGNORED
            } else {
                barrier.source_queue_family
            })
            .dst_queue_family_index(if concurrent {
                vk::QUEUE_FAMILY_IGNORED
            } else {
                barrier.destination_queue_family
            })
            .image(handle)
            .subresource_range(subresource_range(&self.scene.native_range(image, range))))
    }

    fn mark_host_descriptor_spans(&mut self, capture: &Capture, frame: u32) {
        for write in &capture.host_descriptor_writes {
            if write.frame_index > frame {
                continue;
            }
            for range in &write.ranges {
                self.push_nondeterministic(range.memory, range.offset, range.size);
                for entry in capture.objects.iter() {
                    let godray_model::vulkan::Object::Buffer(buffer) = &entry.object else {
                        continue;
                    };
                    let Some(memory) = buffer.memory.memory else {
                        continue;
                    };
                    if memory != range.memory {
                        continue;
                    }
                    let start = range.offset.max(buffer.memory.offset);
                    let end = range
                        .offset
                        .saturating_add(range.size)
                        .min(buffer.memory.offset.saturating_add(buffer.size));
                    if end > start {
                        self.push_nondeterministic(
                            entry.id,
                            start - buffer.memory.offset,
                            end - start,
                        );
                    }
                }
            }
        }
    }

    fn push_nondeterministic(&mut self, resource: ObjectId, offset: u64, width: u64) {
        self.nondeterministic
            .entry(resource)
            .or_default()
            .push(crate::patch::Span { offset, width });
    }

    fn propagate_nondeterministic(&mut self, capture: &Capture) {
        if self.nondeterministic.is_empty() && self.nondeterministic_copies.is_empty() {
            return;
        }
        let aliases: Vec<(ObjectId, ObjectId, u64, u64)> = capture
            .objects
            .iter()
            .filter_map(|entry| {
                let Object::Buffer(buffer) = &entry.object else {
                    return None;
                };
                let memory = buffer.memory.memory.filter(|id| !id.is_none())?;
                (buffer.size > 0).then_some((entry.id, memory, buffer.memory.offset, buffer.size))
            })
            .collect();
        let copies = std::mem::take(&mut self.nondeterministic_copies);
        let mut spans = std::mem::take(&mut self.nondeterministic);
        for list in spans.values_mut() {
            merge_nondeterministic_spans(list);
        }
        loop {
            let snapshot = spans.clone();
            let mut added = false;
            for &(buffer, memory, offset, size) in &aliases {
                if let Some(list) = snapshot.get(&buffer) {
                    for span in list {
                        let start = span.offset;
                        let end = start.saturating_add(span.width).min(size);
                        if end > start {
                            added |= push_nondeterministic_span(
                                &mut spans,
                                memory,
                                offset.saturating_add(start),
                                end - start,
                            );
                        }
                    }
                }
                if let Some(list) = snapshot.get(&memory) {
                    let limit = offset.saturating_add(size);
                    for span in list {
                        let start = span.offset.max(offset);
                        let end = span.offset.saturating_add(span.width).min(limit);
                        if end > start {
                            added |= push_nondeterministic_span(
                                &mut spans,
                                buffer,
                                start - offset,
                                end - start,
                            );
                        }
                    }
                }
            }
            for copy in &copies {
                let Some(list) = snapshot.get(&copy.source) else {
                    continue;
                };
                let copy_end = copy.source_offset.saturating_add(copy.size);
                for span in list {
                    let start = span.offset.max(copy.source_offset);
                    let end = span.offset.saturating_add(span.width).min(copy_end);
                    if end > start {
                        added |= push_nondeterministic_span(
                            &mut spans,
                            copy.destination,
                            copy.destination_offset
                                .saturating_add(start - copy.source_offset),
                            end - start,
                        );
                    }
                }
            }
            if !added {
                break;
            }
            for list in spans.values_mut() {
                merge_nondeterministic_spans(list);
            }
        }
        self.nondeterministic = spans;
    }

    fn pipeline_layout_of(
        &self,
        capture: &Capture,
        pipeline: ObjectId,
    ) -> Result<vk::PipelineLayout, Error> {
        let entry = capture
            .objects
            .get(pipeline)
            .ok_or(Error::MissingObject(pipeline.raw()))?;
        let layout = match &entry.object {
            godray_model::vulkan::Object::GraphicsPipeline(pipeline) => pipeline.layout,
            godray_model::vulkan::Object::ComputePipeline(pipeline) => pipeline.layout,
            godray_model::vulkan::Object::RayTracingPipeline(pipeline) => pipeline.layout,
            godray_model::vulkan::Object::DataGraphPipeline(pipeline) => pipeline.layout,
            godray_model::vulkan::Object::ExecutionGraphPipeline(pipeline) => pipeline.layout,
            _ => {
                return Err(Error::UnsupportedObject {
                    id: pipeline.raw(),
                    operation: "pipeline layout",
                });
            }
        };
        if layout.is_none() {
            return Ok(vk::PipelineLayout::null());
        }
        self.scene
            .pipeline_layouts
            .get(&layout)
            .copied()
            .ok_or(Error::MissingObject(layout.raw()))
    }

    fn join_cross_device(&mut self, device: usize) -> Result<(), Error> {
        if device >= self.federation.realms.len() {
            return Ok(());
        }
        if self.cross_joined.insert(device) {
            self.warnings.push(format!(
                "a cross-device semaphore wait joined device {device} before continuing"
            ));
        }
        check("vkDeviceWaitIdle", unsafe {
            self.federation.realm(device).device.device_wait_idle()
        })?;
        Ok(())
    }

    fn host_wait_device(
        capture: &Capture,
        event: &godray_model::vulkan::HostEvent,
    ) -> Option<usize> {
        let object_device = |id: ObjectId| {
            capture
                .objects
                .get(id)
                .and_then(|entry| entry.device)
                .map(|device| device as usize)
        };
        match &event.kind {
            godray_model::vulkan::HostEventKind::FenceWait { fences, .. } => {
                fences.iter().find_map(|fence| object_device(*fence))
            }
            godray_model::vulkan::HostEventKind::QueueIdle { queue } => {
                capture.queues.get(queue).map(|info| info.device as usize)
            }
            godray_model::vulkan::HostEventKind::SemaphoreWait { semaphores } => semaphores
                .iter()
                .find_map(|(semaphore, _)| object_device(*semaphore)),
            godray_model::vulkan::HostEventKind::EventWait { event } => object_device(*event),
            _ => None,
        }
    }

    fn apply_host_event(
        &mut self,
        capture: &Capture,
        frame: u32,
        event: &godray_model::vulkan::HostEvent,
    ) -> Result<(), Error> {
        match &event.kind {
            godray_model::vulkan::HostEventKind::Event { .. } => Ok(()),
            godray_model::vulkan::HostEventKind::SemaphoreSignal { semaphore, value } => {
                let Some(handle) = self.scene.semaphores.get(semaphore).copied() else {
                    return Ok(());
                };
                let device = &self.federation.realm(self.scene.owner(*semaphore)?).device;
                let info = ash::vk::SemaphoreSignalInfo::default()
                    .semaphore(handle)
                    .value(*value);
                check("vkSignalSemaphore", unsafe {
                    device.signal_semaphore(&info)
                })?;
                Ok(())
            }
            godray_model::vulkan::HostEventKind::FenceWait { .. } => {
                if let Some(device) = Self::host_wait_device(capture, event) {
                    self.join_host_device(device)?;
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::QueueIdle { .. } => {
                if let Some(device) = Self::host_wait_device(capture, event) {
                    self.join_host_device(device)?;
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::SemaphoreWait { .. }
            | godray_model::vulkan::HostEventKind::EventWait { .. } => {
                if let Some(device) = Self::host_wait_device(capture, event) {
                    self.join_host_device(device)?;
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::FenceReset { .. } => Ok(()),
            godray_model::vulkan::HostEventKind::OpticalFlowBind {
                session,
                binding,
                view,
                layout,
            } => {
                let call = self
                    .scene
                    .owner(*session)
                    .ok()
                    .and_then(|owner| {
                        self.federation
                            .realm(owner)
                            .optional
                            .bind_optical_flow_session_image
                    })
                    .ok_or(Error::MissingExtension("VK_NV_optical_flow"))?;
                let session_handle = self.scene.optical_flow_session(*session)?;
                let view_handle = if view.is_none() {
                    vk::ImageView::null()
                } else {
                    self.scene.view(*view)?
                };
                let realm = self.scene.owner(*session)?;
                let result = unsafe {
                    call(
                        self.federation.realm(realm).device.handle(),
                        session_handle,
                        vk::OpticalFlowSessionBindingPointNV::from_raw(*binding as i32),
                        view_handle,
                        vk::ImageLayout::from_raw(*layout as i32),
                    )
                };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkBindOpticalFlowSessionImageNV",
                        source: result,
                    });
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::VideoSessionParametersUpdate {
                parameters,
                update,
            } => crate::video::update_session_parameters(
                self.realm(),
                &self.scene,
                *parameters,
                update,
            ),
            godray_model::vulkan::HostEventKind::GpaClockMode { device, info } => {
                let realm = *device as usize;
                if realm >= self.federation.realms.len() {
                    return Err(Error::DeviceOutOfRange {
                        object: ObjectId::NONE,
                        device: *device,
                        realms: self.federation.realms.len(),
                    });
                }
                if info.clock_mode == godray_model::vulkan::gpa::GPA_DEVICE_CLOCK_MODE_QUERY_AMD {
                    return Ok(());
                }
                let optional = &self.federation.realm(realm).optional;
                let set = optional
                    .set_gpa_device_clock_mode_amd
                    .ok_or(Error::MissingExtension("VK_AMD_gpa_interface"))?;
                let raw = godray_model::vulkan::gpa::GpaDeviceClockModeInfoAmd {
                    s_type:
                        godray_model::vulkan::gpa::STRUCTURE_TYPE_GPA_DEVICE_CLOCK_MODE_INFO_AMD,
                    p_next: std::ptr::null(),
                    clock_mode: info.clock_mode as i32,
                    memory_clock_ratio_to_peak: info.memory_clock_ratio_to_peak,
                    engine_clock_ratio_to_peak: info.engine_clock_ratio_to_peak,
                };
                let result = unsafe { set(self.federation.realm(realm).device.handle(), &raw) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkSetGpaDeviceClockModeAMD",
                        source: result,
                    });
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::GpaDeviceClockInfo { .. } => Ok(()),
            godray_model::vulkan::HostEventKind::GpaSessionReset { session } => {
                let realm = self.scene.owner(*session)?;
                let context = self.federation.realm(realm);
                let reset = context
                    .optional
                    .reset_gpa_session_amd
                    .ok_or(Error::MissingExtension("VK_AMD_gpa_interface"))?;
                let handle = self.scene.gpa_session(context, *session)?;
                let result = unsafe { reset(context.device.handle(), handle) };
                if result != vk::Result::SUCCESS {
                    return Err(Error::Vulkan {
                        call: "vkResetGpaSessionAMD",
                        source: result,
                    });
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::GpaSessionStatus { .. } => Ok(()),
            godray_model::vulkan::HostEventKind::ExternalComputeQueueData {
                queue,
                device_index,
                data,
            } => {
                let realm = self.scene.owner(*queue)?;
                let context = self.federation.realm(realm);
                let handle = self.scene.external_compute_queue(*queue)?;
                let get = context
                    .optional
                    .get_external_compute_queue_data_nv
                    .ok_or(Error::MissingExtension("VK_NV_external_compute_queue"))?;
                let mut params = godray_model::vulkan::external_compute::ExternalComputeQueueDataParamsNv {
                    s_type: godray_model::vulkan::external_compute::STRUCTURE_TYPE_EXTERNAL_COMPUTE_QUEUE_DATA_PARAMS_NV,
                    p_next: std::ptr::null(),
                    device_index: *device_index,
                };
                let required =
                    usize::try_from(context.external_compute_queue_data_size).unwrap_or(usize::MAX);
                if required
                    > godray_model::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES
                {
                    return Err(Error::UnsupportedCapture(format!(
                        "replay's external compute queue reads {required} bytes, above the {} byte capture limit",
                        godray_model::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES
                    )));
                }
                let size = data.len().max(required);
                let mut replayed = vec![0u8; size];
                if size != 0 {
                    unsafe { get(handle, &mut params, replayed.as_mut_ptr().cast()) };
                }
                replayed.truncate(data.len());
                if replayed != *data {
                    let differing = replayed
                        .iter()
                        .zip(data.iter())
                        .filter(|(left, right)| left != right)
                        .count();
                    self.warnings.push(format!(
                        "external compute queue #{} replayed {differing} differing byte(s) of its captured data blob",
                        queue.raw()
                    ));
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::GpaSessionResults { data, .. } => {
                if !data.is_empty() && !self.gpa_results_warned {
                    self.gpa_results_warned = true;
                    self.warnings.push(
                        "the capture read GPU Performance API session results, whose hardware counter readings replay does not reproduce or compare".to_owned(),
                    );
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::DeferredOperationCreate { operation } => {
                let _ = self.scene.deferred_operation(*operation)?;
                Ok(())
            }
            godray_model::vulkan::HostEventKind::DeferredOperationDestroy { operation } => {
                self.scene.destroy_deferred_operation(*operation)
            }
            godray_model::vulkan::HostEventKind::DeferredOperationSubmit { operation, .. } => {
                let _ = self.scene.deferred_operation(*operation)?;
                Ok(())
            }
            godray_model::vulkan::HostEventKind::DeferredOperationMaxConcurrency {
                operation,
                ..
            } => {
                let realm = self.scene.owner(*operation)?;
                let handle = self.scene.deferred_operation(*operation)?;
                let context = self.federation.realm(realm);
                let query = context
                    .optional
                    .get_deferred_operation_max_concurrency_khr
                    .ok_or(Error::MissingExtension("VK_KHR_deferred_host_operations"))?;
                let _ = unsafe { query(context.device.handle(), handle) };
                Ok(())
            }
            godray_model::vulkan::HostEventKind::DeferredOperationJoin { operation, result } => {
                let realm = self.scene.owner(*operation)?;
                let handle = self.scene.deferred_operation(*operation)?;
                let context = self.federation.realm(realm);
                let join = context
                    .optional
                    .deferred_operation_join_khr
                    .ok_or(Error::MissingExtension("VK_KHR_deferred_host_operations"))?;
                let replayed = unsafe { join(context.device.handle(), handle) };
                if replayed != vk::Result::SUCCESS
                    && replayed != vk::Result::THREAD_IDLE_KHR
                    && replayed != vk::Result::THREAD_DONE_KHR
                {
                    return Err(Error::Vulkan {
                        call: "vkDeferredOperationJoinKHR",
                        source: replayed,
                    });
                }
                if *result != vk::Result::SUCCESS.as_raw()
                    && *result != vk::Result::THREAD_IDLE_KHR.as_raw()
                    && *result != vk::Result::THREAD_DONE_KHR.as_raw()
                {
                    self.warnings.push(format!(
                        "deferred operation #{} was captured joining with result {result} but replay joined with {replayed:?}",
                        operation.raw()
                    ));
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::DeferredOperationResult { operation, result } => {
                let realm = self.scene.owner(*operation)?;
                let handle = self.scene.deferred_operation(*operation)?;
                let context = self.federation.realm(realm);
                let get = context
                    .optional
                    .get_deferred_operation_result_khr
                    .ok_or(Error::MissingExtension("VK_KHR_deferred_host_operations"))?;
                let replayed = unsafe { get(context.device.handle(), handle) };
                if replayed == vk::Result::NOT_READY {
                    return Err(Error::UnsupportedCapture(format!(
                        "deferred operation #{} replayed pending while its captured result was {result}",
                        operation.raw()
                    )));
                }
                if replayed.as_raw() != *result {
                    self.warnings.push(format!(
                        "deferred operation #{} replayed result {} but the capture recorded {result}",
                        operation.raw(),
                        replayed.as_raw()
                    ));
                }
                Ok(())
            }
            godray_model::vulkan::HostEventKind::BuildAccelerationStructures { .. }
            | godray_model::vulkan::HostEventKind::CopyAccelerationStructure { .. }
            | godray_model::vulkan::HostEventKind::CopyAccelerationStructureToMemory { .. }
            | godray_model::vulkan::HostEventKind::CopyMemoryToAccelerationStructure { .. }
            | godray_model::vulkan::HostEventKind::BuildMicromaps { .. }
            | godray_model::vulkan::HostEventKind::CopyMicromap { .. }
            | godray_model::vulkan::HostEventKind::CopyMicromapToMemory { .. }
            | godray_model::vulkan::HostEventKind::CopyMemoryToMicromap { .. }
            | godray_model::vulkan::HostEventKind::WriteAccelerationStructuresProperties {
                ..
            }
            | godray_model::vulkan::HostEventKind::WriteMicromapsProperties { .. } => {
                self.drain_device()?;
                let outcome = crate::hostrt::apply(
                    &mut self.scene,
                    &self.federation,
                    capture,
                    frame,
                    &mut self.patcher,
                    &event.kind,
                    &mut self.warnings,
                );
                self.drain_device()?;
                outcome
            }
        }
    }

    fn join_host_device(&mut self, device: usize) -> Result<(), Error> {
        if device >= self.federation.realms.len() {
            return Ok(());
        }
        if self.host_joined.insert(device) {
            self.warnings.push(format!(
                "the host waited for device {device} during the captured frame, so replay joined that device's submitted work before continuing"
            ));
        }
        check("vkDeviceWaitIdle", unsafe {
            self.federation.realm(device).device.device_wait_idle()
        })?;
        Ok(())
    }

    fn seed_event_states(&mut self, capture: &Capture, frame: u32) {
        let mut seeds: Vec<(ObjectId, bool)> = Vec::new();
        for operation in capture.frame_ops_for(frame) {
            match operation {
                crate::frame::FrameOp::EventStates(states) => {
                    seeds.extend(states.states.iter().copied());
                }
                crate::frame::FrameOp::HostEvent(event) => {
                    if let godray_model::vulkan::HostEventKind::Event { event: target, .. } =
                        &event.kind
                    {
                        self.neutralized_events.insert(*target);
                    }
                }
                _ => {}
            }
        }
        for (target, signaled) in seeds {
            if !signaled {
                continue;
            }
            let Ok(handle) = self.scene.event(target) else {
                continue;
            };
            let Ok(owner) = self.scene.owner(target) else {
                continue;
            };
            let device = &self.federation.realm(owner).device;
            if unsafe { device.set_event(handle) }.is_ok() {
                self.neutralized_events.insert(target);
            }
        }
        if !self.neutralized_events.is_empty() {
            self.warnings.push(format!(
                "the host modified event(s) {} during the captured frame, so their wait timing cannot be reproduced exactly; their waits in replay keep only the pipeline barrier effects, whose proof contribution is unchanged",
                self.neutralized_events
                    .iter()
                    .map(|event| format!("#{}", event.raw()))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
    }

    fn apply_host_op(
        &mut self,
        capture: &Capture,
        frame: u32,
        operation: &HostOp,
    ) -> Result<(), Error> {
        match operation {
            HostOp::Event(event) => self.apply_host_event(capture, frame, event),
            HostOp::QueryReset(reset) => self.apply_query_pool_reset(reset),
        }
    }

    fn apply_query_pool_reset(
        &self,
        reset: &godray_model::vulkan::QueryPoolReset,
    ) -> Result<(), Error> {
        let Some(handle) = self.scene.query_pool(reset.pool)? else {
            return Ok(());
        };
        unsafe {
            self.federation
                .realm(self.scene.owner(reset.pool)?)
                .device
                .reset_query_pool(handle, reset.first, reset.count)
        };
        Ok(())
    }

    fn update_pipeline_indirect_buffers(
        &mut self,
        capture: &Capture,
        frame: u32,
    ) -> Result<(), Error> {
        let pipelines: Vec<(ObjectId, godray_model::vulkan::PipelineIndirectBuffer)> = capture
            .objects
            .iter()
            .filter_map(|entry| match &entry.object {
                Object::ComputePipeline(pipeline) => {
                    pipeline.indirect.map(|indirect| (entry.id, indirect))
                }
                _ => None,
            })
            .collect();
        for (id, indirect) in pipelines {
            if !self.scene.compute_pipelines.contains_key(&id) {
                continue;
            }
            let realm = self.federation.realm_of(capture, id)?;
            let context = self.federation.realm(realm);
            let Some(update) = context.optional.cmd_update_pipeline_indirect_buffer_nv else {
                return Err(Error::MissingExtension(
                    "VK_NV_device_generated_commands_compute",
                ));
            };
            let (queue, family) = context.upload_queue(capture, frame)?;
            let handle = self.scene.pipeline(id)?;
            context.one_shot(queue, family, |buffer| {
                unsafe { update(buffer, vk::PipelineBindPoint::COMPUTE, handle) };
                Ok::<(), Error>(())
            })??;
            self.nondeterministic
                .entry(indirect.buffer)
                .or_default()
                .push(crate::patch::Span {
                    offset: indirect.offset,
                    width: indirect.size,
                });
        }
        Ok(())
    }

    fn execute_micromap_prestate(&mut self, capture: &Capture, frame: u32) -> Result<(), Error> {
        if capture.micromap_builds.is_empty() {
            return Ok(());
        }
        let mut grouped: BTreeMap<usize, Vec<&Vec<godray_model::vulkan::MicromapBuild>>> =
            BTreeMap::new();
        for (micromap, chain) in &capture.micromap_builds {
            if chain.is_empty() || capture.objects.get(*micromap).is_none() {
                continue;
            }
            let realm = self.federation.realm_of(capture, *micromap)?;
            grouped.entry(realm).or_default().push(chain);
        }
        for (realm, chains) in grouped {
            let context = self.federation.realm(realm);
            let (queue, family) = context.upload_queue(capture, frame)?;
            let Replayer { scene, .. } = self;
            let count = chains.len();
            let recorded = context.one_shot(queue, family, |buffer| {
                for chain in chains {
                    for build in chain {
                        record_micromap_build(scene, context, buffer, build)?;
                    }
                }
                let barrier = vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                    .dst_access_mask(vk::AccessFlags::MEMORY_READ);
                unsafe {
                    context.device.cmd_pipeline_barrier(
                        buffer,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::DependencyFlags::empty(),
                        std::slice::from_ref(&barrier),
                        &[],
                        &[],
                    )
                };
                Ok::<(), Error>(())
            });
            recorded??;
            self.warnings.push(format!(
                "rebuilt {count} micromap(s) that the capture built before its frame"
            ));
        }
        for realm in self.federation.active_indices() {
            self.scene.scratch_release(realm);
        }
        Ok(())
    }

    fn execute_prestate(
        &mut self,
        capture: &Capture,
        frame: u32,
        prestate: &[(ObjectId, Vec<AccelerationStructureBuild>)],
    ) -> Result<(), Error> {
        if prestate.is_empty() {
            return Ok(());
        }
        let mut grouped: BTreeMap<usize, Vec<&Vec<AccelerationStructureBuild>>> = BTreeMap::new();
        for (_, chain) in prestate {
            let Some(build) = chain.first() else {
                continue;
            };
            let realm = self.federation.realm_of(capture, build.destination)?;
            grouped.entry(realm).or_default().push(chain);
        }
        for (realm, chains) in grouped {
            let context = self.federation.realm(realm);
            let (queue, family) = context.upload_queue(capture, frame)?;
            let Replayer {
                scene, warnings, ..
            } = self;
            let chain_count = chains.len();
            let recorded = context.one_shot(queue, family, |buffer| {
                let barrier = vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                    .dst_access_mask(vk::AccessFlags::MEMORY_READ);
                unsafe {
                    context.device.cmd_pipeline_barrier(
                        buffer,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::PipelineStageFlags::ALL_COMMANDS,
                        vk::DependencyFlags::empty(),
                        std::slice::from_ref(&barrier),
                        &[],
                        &[],
                    )
                };
                for chain in chains {
                    for build in chain {
                        scene.scratch_release(realm);
                        record_acceleration_build(scene, context, capture, buffer, build, None)?;
                        scene.barrier_builds(&context.device, buffer, realm)?;
                    }
                }
                Ok::<(), Error>(())
            });
            recorded??;
            warnings.push(format!(
                "rebuilt {} acceleration structure(s) that the capture built before its frame",
                chain_count
            ));
        }
        for realm in self.federation.active_indices() {
            self.scene.scratch_release(realm);
        }
        Ok(())
    }

    fn execute(
        &mut self,
        capture: &Capture,
        frame: u32,
        sparse_binds: &[godray_model::vulkan::SparseBind],
        model: &crate::frame::Frame,
        profile: bool,
        profile_counters: bool,
    ) -> Result<(), Error> {
        if profile {
            let active: Vec<usize> = self.federation.active_indices().collect();
            for index in active {
                self.profilers[index] = Some(crate::profile::Profiler::new(
                    self.federation.realm(index).timestamp_period,
                    profile_counters,
                ));
            }
            self.profile_events = profile_events(model);
        }
        self.seed_event_states(capture, frame);
        let submissions: Vec<&Submission> = capture
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                crate::frame::FrameOp::Submit(submission) => Some(submission),
                _ => None,
            })
            .collect();
        let mut operations: Vec<crate::schedule::Operation<'_>> = submissions
            .iter()
            .map(|submission| crate::schedule::Operation::Submit(submission))
            .collect();
        operations.extend(
            sparse_binds
                .iter()
                .map(crate::schedule::Operation::SparseBind),
        );
        operations.sort_by_key(crate::schedule::Operation::sequence);
        let mut plan = crate::schedule::plan(capture, frame, &operations)?;
        let signaled = capture
            .signaled_semaphores
            .get(&frame)
            .cloned()
            .unwrap_or_default();
        let timelines = capture
            .timeline_values
            .get(&frame)
            .cloned()
            .unwrap_or_default();
        let mut realms = Vec::with_capacity(operations.len());
        for operation in &operations {
            realms.push(operation_realm(&self.federation, capture, operation)?);
        }
        let planned = crate::schedule::lead_frame_waits(
            &mut plan,
            &signaled,
            &timelines,
            &capture.semaphore_external,
            |index, wait| semaphore_realm(capture, wait.semaphore) == Some(realms[index]),
        );
        let before_frame_waits = planned.unsatisfied_waits;
        let before_frame_semaphores = planned.unsatisfied;
        let mut leading = planned.signals;
        self.signal_timeline_leading(capture, &planned.timeline)?;
        if before_frame_waits > 0 {
            self.warnings.push(format!(
                "{before_frame_waits} wait(s) on semaphore(s) {} that the capture does not prove were signaled before frame {frame} were treated as satisfied, because replay starts from the content the capture holds for that moment",
                before_frame_semaphores
                    .iter()
                    .map(|semaphore| format!("#{}", semaphore.raw()))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        let mut pending_writes: Vec<godray_model::vulkan::HostWrite> = capture
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                crate::frame::FrameOp::HostWrite(write) => Some(write.clone()),
                _ => None,
            })
            .collect();
        crate::hostdescriptor::strip_host_writes(capture, frame, &mut pending_writes);
        pending_writes.sort_by_key(|write| write.sequence);
        let host_wait = capture.frame_ops_for(frame).any(|operation| {
            matches!(
                operation,
                crate::frame::FrameOp::HostEvent(event)
                    if matches!(
                        event.kind,
                        godray_model::vulkan::HostEventKind::FenceWait { .. }
                            | godray_model::vulkan::HostEventKind::QueueIdle { .. }
                            | godray_model::vulkan::HostEventKind::SemaphoreWait { .. }
                            | godray_model::vulkan::HostEventKind::EventWait { .. }
                    )
            )
        });
        let ordered = if pending_writes.is_empty() && !host_wait {
            plan.order.clone()
        } else {
            if plan.order != (0..operations.len()).collect::<Vec<usize>>() {
                let reason = match (pending_writes.is_empty(), host_wait) {
                    (false, false) => "host writes to mapped memory",
                    (true, true) => "host waits for device completion",
                    _ => "host writes and host waits",
                };
                self.warnings.push(format!(
                    "the frame holds {reason}, so replay executed its submissions in the order the capture recorded them"
                ));
            }
            (0..operations.len()).collect()
        };
        let mut recording_binds: Vec<&godray_model::vulkan::HostEvent> = capture
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                crate::frame::FrameOp::HostEvent(event)
                    if matches!(
                        event.kind,
                        godray_model::vulkan::HostEventKind::OpticalFlowBind { .. }
                            | godray_model::vulkan::HostEventKind::VideoSessionParametersUpdate { .. }
                    ) =>
                {
                    Some(event)
                }
                _ => None,
            })
            .collect();
        recording_binds.sort_by_key(|event| event.sequence);
        let mut next_recording_bind = 0usize;
        let mut recorded: Vec<Option<Recorded<'_>>> = Vec::with_capacity(operations.len());
        for (operation_index, operation) in operations.iter().enumerate() {
            let crate::schedule::Operation::Submit(submission) = operation else {
                recorded.push(None);
                continue;
            };
            while let Some(event) = recording_binds.get(next_recording_bind)
                && event.sequence < submission.sequence
            {
                self.apply_host_event(capture, frame, event)?;
                next_recording_bind += 1;
            }
            let count = submission.command_buffers.len() as u32;
            let family = self.family_of(capture, submission.queue)?;
            let submission_sequence = submission.sequence;
            self.sync_custom_border_colors(capture, frame, submission_sequence)?;
            self.recording_realm = self.federation.queue_device(capture, submission.queue)?;
            let pool = self.realm().pool(family)?;
            self.descriptor_sequence = submission.descriptor_sequence;
            let pending =
                pending_writes.partition_point(|write| write.sequence < submission.sequence);
            let batch: Vec<godray_model::vulkan::HostWrite> =
                pending_writes.drain(..pending).collect();
            let mut staged: Vec<(usize, usize)> = Vec::new();
            if !batch.is_empty() {
                staged = self.stage_host_writes(&batch)?;
            }
            let mut foreign: Vec<usize> = Vec::new();
            let mut lead_indices: Vec<usize> = Vec::new();
            for (group_realm, index) in &staged {
                if *group_realm == self.recording_realm {
                    lead_indices.push(*index);
                } else {
                    foreign.push(*index);
                }
            }
            for index in foreign {
                let realm = self.host_write_staging[index].realm;
                let context = self.federation.realm(realm);
                let (queue, family) = context.upload_queue(capture, frame)?;
                let device = &self.federation.realm(realm).device;
                let scene = &self.scene;
                let staging_ref = &self.host_write_staging[index];
                let aliases = &mut self.host_write_aliases;
                context.one_shot(queue, family, |command_buffer| {
                    record_host_write_copies(
                        device,
                        scene,
                        command_buffer,
                        staging_ref,
                        aliases,
                        realm,
                    )
                })??;
            }
            let lead = lead_indices.len() as u32;
            let total = count + lead;
            let buffers = if total == 0 {
                Vec::new()
            } else {
                let allocate = vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(total);
                let buffers = check("vkAllocateCommandBuffers", unsafe {
                    self.realm().device.allocate_command_buffers(&allocate)
                })?;
                self.command_buffer_count += buffers.len();
                buffers
            };
            for (lead_index, index) in lead_indices.iter().enumerate() {
                let lead_buffer = buffers[lead_index];
                let copies = &self.host_write_staging[*index];
                let realm = copies.realm;
                let begin_info = vk::CommandBufferBeginInfo::default();
                check("vkBeginCommandBuffer", unsafe {
                    self.realm()
                        .device
                        .begin_command_buffer(lead_buffer, &begin_info)
                })?;
                let device = self.federation.realm(self.recording_realm).device.clone();
                record_host_write_copies(
                    &device,
                    &self.scene,
                    lead_buffer,
                    copies,
                    &mut self.host_write_aliases,
                    realm,
                )?;
                check("vkEndCommandBuffer", unsafe {
                    self.realm().device.end_command_buffer(lead_buffer)
                })?;
            }
            for (buffer, recording) in buffers
                .iter()
                .skip(lead as usize)
                .zip(submission.command_buffers.iter())
            {
                self.record_primary(capture, *buffer, recording.recording, family)?;
            }
            if self.suspended.is_some() {
                return Err(Error::UnresumedRendering);
            }
            recorded.push(Some(Recorded {
                submission,
                realm: self.recording_realm,
                pool,
                buffers,
                host_writes: !staged.is_empty(),
                leading: std::mem::take(&mut leading[operation_index]),
            }));
            trace(&format!("recorded {count} command buffers"));
        }
        for (realm_index, profiler) in self.profilers.iter().enumerate() {
            let Some(profiler) = profiler else {
                continue;
            };
            let context = self.federation.realm(realm_index);
            let (queue, family) = context.upload_queue(capture, frame)?;
            context.one_shot(queue, family, |command_buffer| {
                profiler.reset(&context.device, command_buffer);
                Ok::<(), Error>(())
            })??;
        }
        let mut host_ops: Vec<HostOp> = capture
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                crate::frame::FrameOp::HostEvent(event) => {
                    if matches!(
                        event.kind,
                        godray_model::vulkan::HostEventKind::Event { .. }
                            | godray_model::vulkan::HostEventKind::EventWait { .. }
                            | godray_model::vulkan::HostEventKind::VideoSessionParametersUpdate { .. }
                    ) {
                        None
                    } else {
                        Some(HostOp::Event(event.clone()))
                    }
                }
                crate::frame::FrameOp::QueryPoolReset(reset) => Some(HostOp::QueryReset(*reset)),
                _ => None,
            })
            .collect();
        host_ops.sort_by_key(HostOp::sequence);
        let mut pending_host_ops = host_ops.as_slice();
        for index in &ordered {
            let sequence = operations[*index].sequence();
            self.sync_custom_border_colors(capture, frame, sequence)?;
            while let Some((operation, rest)) = pending_host_ops.split_first()
                && operation.sequence() < sequence
            {
                self.apply_host_op(capture, frame, operation)?;
                pending_host_ops = rest;
            }
            while let Some((event, rest)) = self.pending_host_images.split_first()
                && event.sequence < sequence
            {
                let event = event.clone();
                self.pending_host_images = rest.to_vec();
                self.apply_host_image(capture, frame, &event)?;
            }
            while let Some((event, rest)) = self.pending_host_descriptors.split_first()
                && event.sequence < sequence
            {
                let event = event.clone();
                self.pending_host_descriptors = rest.to_vec();
                self.apply_host_descriptor(capture, &event)?;
            }
            self.apply_deferred_start_contents(capture, frame, sequence)?;
            match operations[*index] {
                crate::schedule::Operation::Submit(_) => {
                    let item = recorded[*index]
                        .as_ref()
                        .expect("godray recorded operation matches its submission");
                    if item.host_writes {
                        self.drain_device()?;
                    }
                    self.submit(capture, item, &plan.waits[*index])?;
                }
                crate::schedule::Operation::SparseBind(bind) => {
                    self.bind_sparse(capture, bind, &plan.waits[*index], &leading[*index])?;
                }
            }
        }
        for operation in pending_host_ops {
            self.apply_host_op(capture, frame, operation)?;
        }
        for event in std::mem::take(&mut self.pending_host_images) {
            self.apply_host_image(capture, frame, &event)?;
        }
        for event in std::mem::take(&mut self.pending_host_descriptors) {
            self.apply_host_descriptor(capture, &event)?;
        }
        self.apply_deferred_start_contents(capture, frame, u64::MAX)?;
        self.sync_custom_border_colors(capture, frame, u64::MAX)?;
        if !pending_writes.is_empty() {
            let batch = std::mem::take(&mut pending_writes);
            self.apply_trailing_host_writes(capture, frame, &batch)?;
        }
        self.federation.wait_idle()?;
        for item in std::mem::take(&mut self.temporary_buffers) {
            let device = &self.federation.realm(item.realm).device;
            unsafe {
                device.destroy_buffer(item.buffer, None);
                device.free_memory(item.memory, None);
            }
        }
        drop(std::mem::take(&mut self.transfers));
        for staging in std::mem::take(&mut self.host_write_staging) {
            let device = &self.federation.realm(staging.realm).device;
            unsafe {
                device.destroy_buffer(staging.buffer, None);
                device.free_memory(staging.memory, None);
            }
        }
        for (realm, alias) in std::mem::take(&mut self.host_write_aliases) {
            unsafe {
                self.federation
                    .realm(realm)
                    .device
                    .destroy_buffer(alias, None);
            }
        }
        let mut profile_samples = Vec::new();
        let mut profile_diagnostics = Vec::new();
        let mut profiling = false;
        for (realm_index, profiler) in std::mem::take(&mut self.profilers).into_iter().enumerate() {
            let Some(profiler) = profiler else {
                continue;
            };
            profiling = true;
            let data = profiler.finish(&self.federation.realm(realm_index).device)?;
            profile_samples.extend(data.samples);
            for diagnostic in data.diagnostics {
                if !profile_diagnostics.contains(&diagnostic) {
                    profile_diagnostics.push(diagnostic);
                }
            }
        }
        if profiling {
            profile_samples.sort_by_key(|sample| sample.event);
            let captured =
                profile_counters.then(|| crate::frame::counters::captured_counters(capture, model));
            self.profile_data = Some(crate::profile::ProfileData {
                samples: profile_samples,
                captured,
                diagnostics: profile_diagnostics,
            });
        }
        for item in recorded.into_iter().flatten() {
            if !item.buffers.is_empty() {
                unsafe {
                    self.federation
                        .realm(item.realm)
                        .device
                        .free_command_buffers(item.pool, &item.buffers);
                }
            }
        }
        for (family, realm, buffer) in std::mem::take(&mut self.secondaries) {
            let context = self.federation.realm(realm);
            let pool = context.pool(family)?;
            unsafe {
                context.device.free_command_buffers(pool, &[buffer]);
            }
        }
        trace("submissions complete");
        Ok(())
    }

    fn stage_host_writes(
        &mut self,
        writes: &[godray_model::vulkan::HostWrite],
    ) -> Result<Vec<(usize, usize)>, Error> {
        let mut grouped: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, write) in writes.iter().enumerate() {
            grouped
                .entry(self.scene.owner(write.memory)?)
                .or_default()
                .push(index);
        }
        let mut staged = Vec::new();
        for (realm, indices) in grouped {
            let mut prepared: Vec<(usize, u64, u64, Vec<u8>)> = Vec::with_capacity(indices.len());
            let mut total = 0u64;
            for index in &indices {
                let write = &writes[*index];
                if write.data.is_empty() {
                    continue;
                }
                let (offset, data) = self.patcher.patched_host_write(write)?;
                let memory_offset = if offset <= write.offset {
                    write
                        .memory_offset
                        .checked_sub(write.offset - offset)
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(format!(
                                "host write at offset {offset} of buffer #{} precedes its backing memory",
                                write.resource.raw()
                            ))
                        })?
                } else {
                    write
                        .memory_offset
                        .checked_add(offset - write.offset)
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(format!(
                                "host write at offset {offset} of buffer #{} overflows its backing memory",
                                write.resource.raw()
                            ))
                        })?
                };
                let staged_offset = total;
                total = align_host_write(total.saturating_add(data.len() as u64));
                prepared.push((*index, memory_offset, staged_offset, data));
            }
            if total == 0 {
                continue;
            }
            let context = self.federation.realm(realm);
            let staging = crate::content::create_staging(context, total)?;
            let pointer = check("vkMapMemory", unsafe {
                context
                    .device
                    .map_memory(staging.memory, 0, total, vk::MemoryMapFlags::empty())
            })?;
            for (_, _, staged_offset, data) in &prepared {
                let Ok(offset) = usize::try_from(*staged_offset) else {
                    continue;
                };
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        data.as_ptr(),
                        pointer.cast::<u8>().add(offset),
                        data.len(),
                    );
                }
            }
            unsafe { context.device.unmap_memory(staging.memory) };
            let placements = prepared
                .into_iter()
                .map(
                    |(index, memory_offset, staged_offset, data)| HostWritePlacement {
                        memory: writes[index].memory,
                        memory_offset,
                        staged_offset,
                        size: data.len() as u64,
                    },
                )
                .collect();
            self.host_write_staging.push(HostWriteStaging {
                realm,
                buffer: staging.buffer,
                memory: staging.memory,
                placements,
            });
            staged.push((realm, self.host_write_staging.len() - 1));
        }
        Ok(staged)
    }

    fn apply_deferred_start_contents(
        &mut self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
    ) -> Result<(), Error> {
        let ids = self.deferred_contents.due(sequence);
        if ids.is_empty() {
            return Ok(());
        }
        self.deferred_contents.remove(&ids);
        self.federation.wait_idle()?;
        let Replayer {
            scene,
            federation,
            warnings,
            patcher,
            transfers,
            content,
            multisample,
            ..
        } = self;
        let stats = crate::content::upload_deferred(
            scene, federation, capture, frame, warnings, patcher, transfers, content, &ids,
        )?;
        multisample.images += stats.images;
        multisample.sample_layers += stats.sample_layers;
        federation.wait_idle()
    }

    fn apply_trailing_host_writes(
        &mut self,
        capture: &Capture,
        frame: u32,
        writes: &[godray_model::vulkan::HostWrite],
    ) -> Result<(), Error> {
        let staged = self.stage_host_writes(writes)?;
        if staged.is_empty() {
            return Ok(());
        }
        self.drain_device()?;
        for (realm, index) in staged {
            let context = self.federation.realm(realm);
            let (queue, family) = context.upload_queue(capture, frame)?;
            let device = &self.federation.realm(realm).device;
            let scene = &self.scene;
            let staging = &self.host_write_staging[index];
            let aliases = &mut self.host_write_aliases;
            context.one_shot(queue, family, |command_buffer| {
                record_host_write_copies(device, scene, command_buffer, staging, aliases, realm)
            })??;
        }
        Ok(())
    }

    fn apply_host_image(
        &mut self,
        capture: &Capture,
        frame: u32,
        event: &godray_model::vulkan::HostImageEvent,
    ) -> Result<(), Error> {
        self.drain_device()?;
        crate::hostimage::apply_one(&mut self.scene, &self.federation, capture, frame, event)?;
        self.drain_device()
    }

    fn apply_host_descriptor(
        &mut self,
        capture: &Capture,
        event: &godray_model::vulkan::HostDescriptorWrite,
    ) -> Result<(), Error> {
        self.drain_device()?;
        crate::hostdescriptor::apply_one(&self.federation, capture, &self.scene, event)?;
        self.drain_device()
    }

    fn drain_device(&self) -> Result<(), Error> {
        self.federation.wait_idle()
    }

    fn sync_custom_border_colors(
        &mut self,
        capture: &Capture,
        frame: u32,
        sequence: u64,
    ) -> Result<(), Error> {
        if capture.border_color_events.is_empty() {
            return Ok(());
        }
        self.drain_device()?;
        crate::bordercolor::sync_to(&self.federation, capture, frame, sequence)
    }

    fn bind_sparse(
        &mut self,
        capture: &Capture,
        bind: &godray_model::vulkan::SparseBind,
        waits: &[SemaphoreSignal],
        leading: &[SemaphoreSignal],
    ) -> Result<(), Error> {
        let realm_index = self.federation.queue_device(capture, bind.queue)?;
        let (local_waits, local_signals) =
            self.local_semaphores(capture, realm_index, waits, &bind.signals)?;
        let injected = self.upload_wait(realm_index);
        let context = self.federation.realm(realm_index);
        let queue = context.queue(bind.queue)?;
        self.signal_leading_sparse(realm_index, queue, leading)?;
        let buffer_binds: Vec<Vec<vk::SparseMemoryBind>> = bind
            .buffers
            .iter()
            .map(|batch| {
                batch
                    .binds
                    .iter()
                    .map(|entry| self.sparse_memory_bind(entry))
                    .collect::<Result<_, _>>()
            })
            .collect::<Result<_, Error>>()?;
        let opaque_binds: Vec<Vec<vk::SparseMemoryBind>> = bind
            .opaque_images
            .iter()
            .map(|batch| {
                batch
                    .binds
                    .iter()
                    .map(|entry| self.sparse_memory_bind(entry))
                    .collect::<Result<_, _>>()
            })
            .collect::<Result<_, Error>>()?;
        let image_binds: Vec<Vec<vk::SparseImageMemoryBind>> = bind
            .images
            .iter()
            .map(|batch| {
                batch
                    .binds
                    .iter()
                    .map(|entry| self.sparse_image_bind(entry))
                    .collect::<Result<_, _>>()
            })
            .collect::<Result<_, Error>>()?;
        let buffer_infos: Vec<vk::SparseBufferMemoryBindInfo<'_>> = bind
            .buffers
            .iter()
            .zip(buffer_binds.iter())
            .map(|(batch, entries)| {
                Ok::<_, Error>(
                    vk::SparseBufferMemoryBindInfo::default()
                        .buffer(self.scene.buffer(batch.resource)?)
                        .binds(entries),
                )
            })
            .collect::<Result<_, _>>()?;
        let opaque_infos: Vec<vk::SparseImageOpaqueMemoryBindInfo<'_>> = bind
            .opaque_images
            .iter()
            .zip(opaque_binds.iter())
            .map(|(batch, entries)| {
                Ok::<_, Error>(
                    vk::SparseImageOpaqueMemoryBindInfo::default()
                        .image(self.scene.image(batch.resource)?)
                        .binds(entries),
                )
            })
            .collect::<Result<_, _>>()?;
        let image_infos: Vec<vk::SparseImageMemoryBindInfo<'_>> = bind
            .images
            .iter()
            .zip(image_binds.iter())
            .map(|(batch, entries)| {
                Ok::<_, Error>(
                    vk::SparseImageMemoryBindInfo::default()
                        .image(self.scene.image(batch.resource)?)
                        .binds(entries),
                )
            })
            .collect::<Result<_, _>>()?;
        let mut wait_semaphores: Vec<vk::Semaphore> = local_waits
            .iter()
            .map(|wait| self.sparse_semaphore(wait))
            .collect::<Result<_, _>>()?;
        if let Some((semaphore, _)) = injected {
            wait_semaphores.push(semaphore);
        }
        let signal_semaphores: Vec<vk::Semaphore> = local_signals
            .iter()
            .map(|signal| self.sparse_semaphore(signal))
            .collect::<Result<_, _>>()?;
        let boundary_data = match &bind.frame_boundary {
            Some(boundary) => {
                crate::frameboundary::FrameBoundaryData::prepare(context, &self.scene, boundary)?
            }
            None => None,
        };
        let mut info = vk::BindSparseInfo::default()
            .wait_semaphores(&wait_semaphores)
            .buffer_binds(&buffer_infos)
            .image_opaque_binds(&opaque_infos)
            .image_binds(&image_infos)
            .signal_semaphores(&signal_semaphores);
        let mut boundary = boundary_data
            .as_ref()
            .map(crate::frameboundary::FrameBoundaryData::info);
        if let Some(boundary) = boundary.as_mut() {
            info = info.push_next(boundary);
        }
        let mut wait_values: Vec<u64> = local_waits.iter().map(|wait| wait.value).collect();
        if let Some((_, value)) = injected {
            wait_values.push(value);
        }
        let signal_values: Vec<u64> = local_signals.iter().map(|signal| signal.value).collect();
        let timeline = injected.is_some()
            || local_waits
                .iter()
                .chain(local_signals.iter())
                .any(|signal| self.scene.timeline(signal.semaphore));
        let mut timeline_info = vk::TimelineSemaphoreSubmitInfo::default()
            .wait_semaphore_values(&wait_values)
            .signal_semaphore_values(&signal_values);
        if timeline {
            info = info.push_next(&mut timeline_info);
        }
        let mut device_group_info =
            (bind.resource_device_index != 0 || bind.memory_device_index != 0).then(|| {
                vk::DeviceGroupBindSparseInfo::default()
                    .resource_device_index(bind.resource_device_index)
                    .memory_device_index(bind.memory_device_index)
            });
        if let Some(group) = device_group_info.as_mut() {
            info = info.push_next(group);
        }
        check("vkQueueBindSparse", unsafe {
            context
                .device
                .queue_bind_sparse(queue, std::slice::from_ref(&info), vk::Fence::null())
        })?;
        trace(&format!(
            "bound sparse memory for sequence {}",
            bind.sequence
        ));
        Ok(())
    }

    fn sparse_memory_bind(
        &self,
        entry: &godray_model::vulkan::SparseMemoryBind,
    ) -> Result<vk::SparseMemoryBind, Error> {
        Ok(vk::SparseMemoryBind::default()
            .resource_offset(entry.resource_offset)
            .size(entry.size)
            .memory(self.sparse_memory(entry.memory)?)
            .memory_offset(entry.memory_offset))
    }

    fn sparse_image_bind(
        &self,
        entry: &godray_model::vulkan::SparseImageBind,
    ) -> Result<vk::SparseImageMemoryBind, Error> {
        let subresource = vk::ImageSubresource::default()
            .aspect_mask(vk::ImageAspectFlags::from_raw(entry.aspect))
            .mip_level(entry.mip_level)
            .array_layer(entry.array_layer);
        let flags = if entry.metadata {
            vk::SparseMemoryBindFlags::METADATA
        } else {
            vk::SparseMemoryBindFlags::empty()
        };
        Ok(vk::SparseImageMemoryBind::default()
            .subresource(subresource)
            .offset(vk::Offset3D {
                x: entry.offset[0],
                y: entry.offset[1],
                z: entry.offset[2],
            })
            .extent(vk::Extent3D {
                width: entry.extent[0],
                height: entry.extent[1],
                depth: entry.extent[2],
            })
            .memory(self.sparse_memory(entry.memory)?)
            .memory_offset(entry.memory_offset)
            .flags(flags))
    }

    fn sparse_memory(&self, id: Option<ObjectId>) -> Result<vk::DeviceMemory, Error> {
        match id {
            Some(id) => self.scene.memory(id),
            None => Ok(vk::DeviceMemory::null()),
        }
    }

    fn sparse_semaphore(&self, signal: &SemaphoreSignal) -> Result<vk::Semaphore, Error> {
        self.scene
            .semaphores
            .get(&signal.semaphore)
            .copied()
            .ok_or(Error::MissingObject(signal.semaphore.raw()))
    }

    fn verify_queries(&mut self, capture: &Capture, frame: u32) -> Result<QueryComparison, Error> {
        let mut comparison = QueryComparison::default();
        if self.truncated {
            for result in &capture.query_results {
                if result.frame_index == frame {
                    comparison.not_reproducible += result.count as usize;
                }
            }
            self.warnings.push(
                "the replay stopped at a boundary before the frame finished, so replay did not reproduce the queries the capture read and left them unproven"
                    .to_owned(),
            );
            return Ok(comparison);
        }
        let latest = latest_query_results(capture, frame);
        for result in &capture.query_results {
            if result.frame_index != frame {
                continue;
            }
            let entry = capture
                .objects
                .get(result.pool)
                .ok_or(Error::MissingObject(result.pool.raw()))?;
            let Object::QueryPool(pool) = &entry.object else {
                return Err(Error::MissingObject(result.pool.raw()));
            };
            match self.query_provenance(pool.kind) {
                QueryProvenance::NotReproducible => {
                    for offset in 0..result.count {
                        let query = result.first + offset;
                        if !result.available(query) {
                            continue;
                        }
                        if latest.get(&(result.pool, query)).copied() != Some(result.sequence) {
                            continue;
                        }
                        comparison.not_reproducible += 1;
                    }
                    continue;
                }
                QueryProvenance::Compared => {}
            }
            let Some(handle) = self.scene.query_pool(result.pool)? else {
                comparison.not_reproducible += result.count as usize;
                continue;
            };
            let counters = result.counters.max(1) as usize;
            let slot = counters + 1;
            let stride = slot * 8;
            let mut data = vec![0u64; result.count as usize * slot];
            let device = &self.federation.realm(self.scene.owner(result.pool)?).device;
            let read = device.fp_v1_0().get_query_pool_results;
            let status = unsafe {
                read(
                    device.handle(),
                    handle,
                    result.first,
                    result.count,
                    data.len() * 8,
                    data.as_mut_ptr().cast(),
                    stride as u64,
                    vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
                )
            };
            if status != vk::Result::SUCCESS && status != vk::Result::NOT_READY {
                return Err(Error::Vulkan {
                    call: "vkGetQueryPoolResults",
                    source: status,
                });
            }
            let mask = result.mask();
            for offset in 0..result.count {
                let query = result.first + offset;
                if !result.available(query) {
                    comparison.unavailable += 1;
                    continue;
                }
                if latest.get(&(result.pool, query)).copied() != Some(result.sequence) {
                    comparison.superseded += 1;
                    continue;
                }
                let base = offset as usize * slot;
                if data[base + counters] == 0 {
                    comparison.unavailable += 1;
                    continue;
                }
                let mut recorded = None;
                let mut compared = 0u32;
                for counter in 0..counters {
                    let replayed = data[base + counter] & mask;
                    let Some(expected) = result
                        .value(query, counter as u32)
                        .map(|value| value & mask)
                    else {
                        continue;
                    };
                    compared += 1;
                    if replayed != expected {
                        recorded = Some((counter, expected, replayed));
                        break;
                    }
                }
                if compared == 0 {
                    comparison.unavailable += 1;
                    continue;
                }
                match recorded {
                    Some((counter, expected, replayed)) => {
                        comparison.mismatched += 1;
                        self.warnings.push(format!(
                            "query {query} counter {counter} of pool #{} replayed {replayed} but the capture recorded {expected}",
                            result.pool.raw()
                        ));
                    }
                    None => comparison.verified += 1,
                }
            }
        }
        if comparison.not_reproducible > 0 {
            self.warnings.push(format!(
                "{} captured query value(s) belong to timestamp, elapsed timer, performance or vendor counter pools, whose readings replay cannot reproduce on another device, so replay reported them without comparing them",
                comparison.not_reproducible
            ));
        }
        Ok(comparison)
    }

    fn query_provenance(&self, kind: godray_model::vulkan::QueryKind) -> QueryProvenance {
        match kind {
            godray_model::vulkan::QueryKind::Occlusion
            | godray_model::vulkan::QueryKind::TransformFeedback
            | godray_model::vulkan::QueryKind::PipelineStatistics
            | godray_model::vulkan::QueryKind::AccelerationStructureProperties => {
                QueryProvenance::Compared
            }
            godray_model::vulkan::QueryKind::Timestamp
            | godray_model::vulkan::QueryKind::TimeElapsed
            | godray_model::vulkan::QueryKind::Performance
            | godray_model::vulkan::QueryKind::VideoEncodeFeedback
            | godray_model::vulkan::QueryKind::Other => QueryProvenance::NotReproducible,
        }
    }

    fn note_query_result_spans(
        &mut self,
        capture: &Capture,
        pool: ObjectId,
        count: u32,
        destination: ObjectId,
        offset: u64,
        stride: u64,
        flags: u32,
    ) {
        let Some(Object::QueryPool(query_pool)) =
            capture.objects.get(pool).map(|entry| &entry.object)
        else {
            return;
        };
        if self.query_provenance(query_pool.kind) == QueryProvenance::Compared {
            return;
        }
        let result = vk::QueryResultFlags::from_raw(flags);
        let availability = result.contains(vk::QueryResultFlags::WITH_AVAILABILITY)
            || result.contains(vk::QueryResultFlags::WITH_STATUS_KHR);
        let packed = query_pool
            .result_layout(result.contains(vk::QueryResultFlags::TYPE_64), availability)
            .slot();
        let stride = match stride {
            0 => packed,
            value => value,
        };
        let spans = self.nondeterministic.entry(destination).or_default();
        for index in 0..u64::from(count) {
            spans.push(crate::patch::Span {
                offset: offset.saturating_add(index.saturating_mul(stride)),
                width: packed,
            });
        }
    }

    fn family_of(&self, capture: &Capture, queue: u32) -> Result<u32, Error> {
        capture
            .queues
            .get(&queue)
            .map(|info| info.family)
            .ok_or(Error::MissingQueue(queue))
    }

    fn upload_wait(&self, realm: usize) -> Option<(vk::Semaphore, u64)> {
        let transfer = self.transfers.get(realm)?.as_ref()?;
        if transfer.final_value() == 0 {
            return None;
        }
        Some((transfer.semaphore(), transfer.final_value()))
    }

    fn local_semaphores(
        &mut self,
        capture: &Capture,
        realm: usize,
        waits: &[SemaphoreSignal],
        signals: &[SemaphoreSignal],
    ) -> Result<(Vec<SemaphoreSignal>, Vec<SemaphoreSignal>), Error> {
        let SemaphoreRoute {
            waits,
            signals,
            foreign_signals,
            producers,
        } = route_semaphores(capture, realm, waits, signals, &self.cross_signals);
        for device in producers {
            self.join_cross_device(device)?;
        }
        for semaphore in foreign_signals {
            self.cross_signals
                .entry(semaphore)
                .or_default()
                .insert(realm);
        }
        Ok((waits, signals))
    }

    fn submit(
        &mut self,
        capture: &Capture,
        item: &Recorded<'_>,
        waits: &[SemaphoreSignal],
    ) -> Result<(), Error> {
        let submission = item.submission;
        let (local_waits, local_signals) =
            self.local_semaphores(capture, item.realm, waits, &submission.signals)?;
        let boundary_data = match &submission.frame_boundary {
            Some(boundary) => crate::frameboundary::FrameBoundaryData::prepare(
                self.federation.realm(item.realm),
                &self.scene,
                boundary,
            )?,
            None => None,
        };
        let queue = self.federation.realm(item.realm).queue(submission.queue)?;
        let counter_pass_index = submission.counter_pass_index.filter(|_| {
            self.federation
                .realm(item.realm)
                .performance_query_supported()
        });
        if counter_pass_index.is_some() {
            self.federation.wait_idle()?;
        }
        self.signal_leading(item.realm, queue, &item.leading)?;
        let injected = self.upload_wait(item.realm);
        let result = match submission.kind {
            SubmissionKind::Submit2 => {
                let mut wait_infos: Vec<vk::SemaphoreSubmitInfo<'_>> = local_waits
                    .iter()
                    .map(|wait| self.semaphore_submit(wait))
                    .collect::<Result<_, _>>()?;
                if let Some((semaphore, value)) = injected {
                    wait_infos.push(
                        vk::SemaphoreSubmitInfo::default()
                            .semaphore(semaphore)
                            .value(value)
                            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
                    );
                }
                let signal_infos: Vec<vk::SemaphoreSubmitInfo<'_>> = local_signals
                    .iter()
                    .map(|signal| self.semaphore_submit(signal))
                    .collect::<Result<_, _>>()?;
                let buffers: Vec<vk::CommandBufferSubmitInfo<'_>> = item
                    .buffers
                    .iter()
                    .enumerate()
                    .map(|(index, buffer)| {
                        vk::CommandBufferSubmitInfo::default()
                            .command_buffer(*buffer)
                            .device_mask(submission.command_buffer_device_mask(index))
                    })
                    .collect();
                let mut performance = counter_pass_index.map(|index| {
                    vk::PerformanceQuerySubmitInfoKHR::default().counter_pass_index(index)
                });
                let mut info = vk::SubmitInfo2::default()
                    .command_buffer_infos(&buffers)
                    .wait_semaphore_infos(&wait_infos)
                    .signal_semaphore_infos(&signal_infos);
                if let Some(performance) = performance.as_mut() {
                    info = info.push_next(performance);
                }
                let mut boundary = boundary_data
                    .as_ref()
                    .map(crate::frameboundary::FrameBoundaryData::info);
                if let Some(boundary) = boundary.as_mut() {
                    info = info.push_next(boundary);
                }
                unsafe {
                    self.federation.realm(item.realm).device.queue_submit2(
                        queue,
                        &[info],
                        vk::Fence::null(),
                    )
                }
            }
            SubmissionKind::Submit => {
                let mut wait_semaphores: Vec<vk::Semaphore> = local_waits
                    .iter()
                    .map(|wait| self.semaphore_handle(wait))
                    .collect::<Result<_, _>>()?;
                let signal_semaphores: Vec<vk::Semaphore> = local_signals
                    .iter()
                    .map(|signal| self.semaphore_handle(signal))
                    .collect::<Result<_, _>>()?;
                let mut stages: Vec<vk::PipelineStageFlags> = local_waits
                    .iter()
                    .map(|wait| vk::PipelineStageFlags::from_raw(wait.stage_mask as u32))
                    .collect();
                if let Some((semaphore, _)) = injected {
                    wait_semaphores.push(semaphore);
                    stages.push(vk::PipelineStageFlags::ALL_COMMANDS);
                }
                let mut wait_values: Vec<u64> = local_waits.iter().map(|wait| wait.value).collect();
                if let Some((_, value)) = injected {
                    wait_values.push(value);
                }
                let signal_values: Vec<u64> =
                    local_signals.iter().map(|signal| signal.value).collect();
                let mut wait_device_indices: Vec<u32> =
                    local_waits.iter().map(|wait| wait.device_index).collect();
                if injected.is_some() {
                    wait_device_indices.push(0);
                }
                let signal_device_indices: Vec<u32> = local_signals
                    .iter()
                    .map(|signal| signal.device_index)
                    .collect();
                let command_buffer_device_masks: Vec<u32> = item
                    .buffers
                    .iter()
                    .enumerate()
                    .map(|(index, _)| submission.command_buffer_device_mask(index))
                    .collect();
                let mut timeline_info = vk::TimelineSemaphoreSubmitInfo::default()
                    .wait_semaphore_values(&wait_values)
                    .signal_semaphore_values(&signal_values);
                let device_group = wait_device_indices.iter().any(|index| *index != 0)
                    || signal_device_indices.iter().any(|index| *index != 0)
                    || command_buffer_device_masks.iter().any(|mask| *mask != 1);
                let mut device_group_info = vk::DeviceGroupSubmitInfo::default()
                    .wait_semaphore_device_indices(&wait_device_indices)
                    .command_buffer_device_masks(&command_buffer_device_masks)
                    .signal_semaphore_device_indices(&signal_device_indices);
                let mut info = vk::SubmitInfo::default()
                    .command_buffers(&item.buffers)
                    .wait_semaphores(&wait_semaphores)
                    .wait_dst_stage_mask(&stages)
                    .signal_semaphores(&signal_semaphores);
                let timeline = injected.is_some()
                    || local_waits
                        .iter()
                        .chain(local_signals.iter())
                        .any(|signal| self.scene.timeline(signal.semaphore));
                if timeline {
                    info = info.push_next(&mut timeline_info);
                }
                if device_group {
                    info = info.push_next(&mut device_group_info);
                }
                let mut performance = counter_pass_index.map(|index| {
                    vk::PerformanceQuerySubmitInfoKHR::default().counter_pass_index(index)
                });
                if let Some(performance) = performance.as_mut() {
                    info = info.push_next(performance);
                }
                let mut boundary = boundary_data
                    .as_ref()
                    .map(crate::frameboundary::FrameBoundaryData::info);
                if let Some(boundary) = boundary.as_mut() {
                    info = info.push_next(boundary);
                }
                unsafe {
                    self.federation.realm(item.realm).device.queue_submit(
                        queue,
                        &[info],
                        vk::Fence::null(),
                    )
                }
            }
        };
        if let Err(source) = result {
            return Err(Error::Submission {
                sequence: submission.sequence,
                queue: submission.queue,
                source,
            });
        }
        trace(&format!("submitted {} command buffers", item.buffers.len()));
        Ok(())
    }

    fn leading_handles(&self, signals: &[SemaphoreSignal]) -> Result<Vec<vk::Semaphore>, Error> {
        signals
            .iter()
            .map(|signal| self.semaphore_handle(signal))
            .collect()
    }

    fn signal_timeline_leading(
        &mut self,
        capture: &Capture,
        values: &BTreeMap<ObjectId, u64>,
    ) -> Result<(), Error> {
        for (&semaphore, &value) in values {
            let Some(handle) = self.scene.semaphores.get(&semaphore).copied() else {
                continue;
            };
            let initial = capture
                .objects
                .get(semaphore)
                .and_then(|entry| match &entry.object {
                    Object::Semaphore(semaphore) if semaphore.timeline => {
                        Some(semaphore.initial_value)
                    }
                    _ => None,
                })
                .ok_or(Error::MissingObject(semaphore.raw()))?;
            if value <= initial {
                continue;
            }
            let owner = self.scene.owner(semaphore)?;
            let device = &self.federation.realm(owner).device;
            let info = ash::vk::SemaphoreSignalInfo::default()
                .semaphore(handle)
                .value(value);
            check("vkSignalSemaphore", unsafe {
                device.signal_semaphore(&info)
            })?;
        }
        Ok(())
    }

    fn signal_leading(
        &self,
        realm: usize,
        queue: vk::Queue,
        signals: &[SemaphoreSignal],
    ) -> Result<(), Error> {
        if signals.is_empty() {
            return Ok(());
        }
        let handles = self.leading_handles(signals)?;
        let info = vk::SubmitInfo::default().signal_semaphores(&handles);
        check("vkQueueSubmit", unsafe {
            self.federation
                .realm(realm)
                .device
                .queue_submit(queue, &[info], vk::Fence::null())
        })?;
        Ok(())
    }

    fn signal_leading_sparse(
        &self,
        realm: usize,
        queue: vk::Queue,
        signals: &[SemaphoreSignal],
    ) -> Result<(), Error> {
        if signals.is_empty() {
            return Ok(());
        }
        let handles = self.leading_handles(signals)?;
        let info = vk::BindSparseInfo::default().signal_semaphores(&handles);
        check("vkQueueBindSparse", unsafe {
            self.federation
                .realm(realm)
                .device
                .queue_bind_sparse(queue, &[info], vk::Fence::null())
        })?;
        Ok(())
    }

    fn semaphore_handle(&self, signal: &SemaphoreSignal) -> Result<vk::Semaphore, Error> {
        self.scene
            .semaphores
            .get(&signal.semaphore)
            .copied()
            .ok_or(Error::MissingObject(signal.semaphore.raw()))
    }

    fn semaphore_submit(
        &self,
        signal: &SemaphoreSignal,
    ) -> Result<vk::SemaphoreSubmitInfo<'static>, Error> {
        let handle = *self
            .scene
            .semaphores
            .get(&signal.semaphore)
            .ok_or(Error::MissingObject(signal.semaphore.raw()))?;
        Ok(vk::SemaphoreSubmitInfo::default()
            .semaphore(handle)
            .value(signal.value)
            .stage_mask(vk::PipelineStageFlags2::from_raw(signal.stage_mask))
            .device_index(signal.device_index))
    }

    fn read_buffers(
        &mut self,
        capture: &Capture,
        frame: u32,
        ranges: &[BufferRange],
    ) -> Result<Vec<BufferRead>, Error> {
        let mut total = 0u64;
        for range in ranges {
            let limit = self
                .scene
                .buffer_sizes
                .get(&range.buffer)
                .copied()
                .ok_or(Error::MissingObject(range.buffer.raw()))?;
            let end = range
                .offset
                .checked_add(range.size)
                .ok_or(Error::BufferRange {
                    id: range.buffer.raw(),
                    offset: range.offset,
                    size: range.size,
                    limit,
                })?;
            if end > limit {
                return Err(Error::BufferRange {
                    id: range.buffer.raw(),
                    offset: range.offset,
                    size: range.size,
                    limit,
                });
            }
            total = align(total + range.size);
        }
        if total == 0 {
            return Ok(ranges
                .iter()
                .map(|range| BufferRead {
                    buffer: range.buffer,
                    offset: range.offset,
                    data: Vec::new(),
                })
                .collect());
        }
        let mut reads: Vec<Option<BufferRead>> = Vec::new();
        reads.resize_with(ranges.len(), || None);
        let mut grouped: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (position, range) in ranges.iter().enumerate() {
            grouped
                .entry(self.scene.owner(range.buffer)?)
                .or_default()
                .push(position);
        }
        for (realm, positions) in grouped {
            let mut group_offsets = Vec::with_capacity(positions.len());
            let mut group_total = 0u64;
            for position in &positions {
                group_offsets.push(group_total);
                group_total = align(group_total + ranges[*position].size);
            }
            if group_total == 0 {
                for (position, _) in positions.iter().zip(group_offsets.iter()) {
                    reads[*position] = Some(BufferRead {
                        buffer: ranges[*position].buffer,
                        offset: ranges[*position].offset,
                        data: Vec::new(),
                    });
                }
                continue;
            }
            let context = self.federation.realm(realm);
            let staging = create_readback_buffer(context, group_total)?;
            let device = &self.federation.realm(realm).device;
            let (queue, family) = context.upload_queue(capture, frame)?;
            unsafe {
                context.one_shot(queue, family, |command_buffer| {
                    for (position, offset) in positions.iter().zip(group_offsets.iter()) {
                        let range = &ranges[*position];
                        if range.size == 0 {
                            continue;
                        }
                        let source = self.scene.buffer(range.buffer)?;
                        let region = vk::BufferCopy::default()
                            .src_offset(range.offset)
                            .dst_offset(*offset)
                            .size(range.size);
                        device.cmd_copy_buffer(command_buffer, source, staging.buffer, &[region]);
                    }
                    Ok::<(), Error>(())
                })??;
            }
            let pointer = check("vkMapMemory", unsafe {
                device.map_memory(staging.memory, 0, group_total, vk::MemoryMapFlags::empty())
            })?;
            let data =
                unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), group_total as usize) };
            for (position, offset) in positions.iter().zip(group_offsets.iter()) {
                let range = &ranges[*position];
                reads[*position] = Some(BufferRead {
                    buffer: range.buffer,
                    offset: range.offset,
                    data: data[*offset as usize..*offset as usize + range.size as usize].to_vec(),
                });
            }
            unsafe {
                device.unmap_memory(staging.memory);
                device.destroy_buffer(staging.buffer, None);
                device.free_memory(staging.memory, None);
            }
        }
        Ok(reads
            .into_iter()
            .zip(ranges.iter())
            .map(|(read, range)| {
                read.unwrap_or(BufferRead {
                    buffer: range.buffer,
                    offset: range.offset,
                    data: Vec::new(),
                })
            })
            .collect())
    }

    fn read_pixels(
        &mut self,
        capture: &Capture,
        frame: u32,
        probes: &[PixelProbe],
    ) -> Result<Vec<PixelValue>, Error> {
        let mut values = Vec::with_capacity(probes.len());
        for probe in probes {
            let Some(Object::Image(image)) =
                capture.objects.get(probe.image).map(|entry| &entry.object)
            else {
                return Err(Error::UnreadablePixel(probe.image));
            };
            let format = match self.scene.emulated_image(probe.image) {
                Some(emulated) => emulated.storage(),
                None => PixelFormat::from_vulkan_code(image.effective_format())
                    .ok_or(Error::UnreadablePixel(probe.image))?,
            };
            let layout = format
                .aspect_layout(probe.aspect)
                .ok_or(Error::UnreadablePixel(probe.image))?;
            let extent = format.level_extent(image.extent, probe.mip_level);
            let window = layout
                .texel_window(probe.aspect, extent, probe.x, probe.y)
                .ok_or(Error::UnreadablePixel(probe.image))?;
            let samples = match image.samples > 1 {
                true => self.read_probe_samples(capture, frame, probe, format, window)?,
                false => vec![self.read_probe_window(capture, frame, probe, window)?],
            };
            values.push(PixelValue {
                probe: *probe,
                format,
                window,
                samples,
            });
        }
        Ok(values)
    }

    fn probe_range(&self, probe: &PixelProbe) -> SubresourceRange {
        SubresourceRange {
            aspect: aspect_flag(probe.aspect),
            base_mip_level: probe.mip_level,
            level_count: 1,
            base_array_layer: probe.array_layer,
            layer_count: 1,
        }
    }

    fn probe_transitions(
        &mut self,
        probe: &PixelProbe,
        layout: vk::ImageLayout,
    ) -> Result<Vec<(SubresourceRange, vk::ImageLayout)>, Error> {
        let range = self.probe_range(probe);
        let transitions = self
            .scene
            .transitions(probe.image, &range, layout.as_raw() as u32)?;
        let mut merged: Vec<(SubresourceRange, vk::ImageLayout)> = Vec::new();
        for transition in godray_model::vulkan::merge_depth_stencil(transitions) {
            let entry = (transition.range, image_layout(transition.from));
            if merged.contains(&entry) {
                continue;
            }
            merged.push(entry);
        }
        Ok(merged)
    }

    fn read_probe_window(
        &mut self,
        capture: &Capture,
        frame: u32,
        probe: &PixelProbe,
        window: godray_image::TexelWindow,
    ) -> Result<Vec<u8>, Error> {
        let realm = self.scene.owner(probe.image)?;
        let total = window.bytes();
        let staging = create_readback_buffer(self.federation.realm(realm), total)?;
        let handle = self.scene.image(probe.image)?;
        let merged = self.probe_transitions(probe, vk::ImageLayout::TRANSFER_SRC_OPTIMAL)?;
        let probing = self.federation.realm(realm);
        let (queue, family) = probing.upload_queue(capture, frame)?;
        probing.one_shot(queue, family, |command_buffer| {
            for (range, current) in &merged {
                barrier(
                    &probing.device,
                    command_buffer,
                    handle,
                    *current,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    subresource_range(range),
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
            }
            let copy = vk::BufferImageCopy::default()
                .buffer_offset(0)
                .buffer_row_length(0)
                .buffer_image_height(0)
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::from_raw(aspect_flag(probe.aspect)))
                        .mip_level(probe.mip_level)
                        .base_array_layer(probe.array_layer)
                        .layer_count(1),
                )
                .image_offset(vk::Offset3D {
                    x: window.offset[0] as i32,
                    y: window.offset[1] as i32,
                    z: 0,
                })
                .image_extent(vk::Extent3D {
                    width: window.extent[0],
                    height: window.extent[1],
                    depth: 1,
                });
            unsafe {
                probing.device.cmd_copy_image_to_buffer(
                    command_buffer,
                    handle,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    staging.buffer,
                    &[copy],
                );
            }
            Ok::<(), Error>(())
        })??;
        let bytes = check("vkMapMemory", unsafe {
            probing
                .device
                .map_memory(staging.memory, 0, total, vk::MemoryMapFlags::empty())
        })
        .map(|pointer| unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), total as usize) })
        .map(<[u8]>::to_vec)?;
        unsafe {
            probing.device.unmap_memory(staging.memory);
            probing.device.destroy_buffer(staging.buffer, None);
            probing.device.free_memory(staging.memory, None);
        }
        Ok(bytes)
    }

    fn read_probe_samples(
        &mut self,
        capture: &Capture,
        frame: u32,
        probe: &PixelProbe,
        format: PixelFormat,
        window: godray_image::TexelWindow,
    ) -> Result<Vec<Vec<u8>>, Error> {
        let unreadable = || Error::UnreadableSample {
            id: probe.image,
            format: format.name(),
            aspect: probe.aspect.name(),
        };
        let packing =
            godray_multisample::SamplePacking::of(format, probe.aspect).ok_or_else(unreadable)?;
        let Some(Object::Image(image)) =
            capture.objects.get(probe.image).map(|entry| &entry.object)
        else {
            return Err(Error::UnreadablePixel(probe.image));
        };
        let view_format =
            godray_multisample::sample_view_format(format, probe.aspect, format.vulkan_code())
                .ok_or_else(unreadable)?;
        let samples = image.samples.max(1);
        let stride = packing.padded_plane_bytes(1, 1).max(4);
        let total = u64::from(samples) * stride;
        let realm = self.scene.owner(probe.image)?;
        let probing = self.federation.realm(realm);
        let staging = create_extraction_buffer(probing, total)?;
        let handle = self.scene.image(probe.image)?;
        let extractor = godray_multisample::Extractor::create(&probing.device)
            .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
        let pool_sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: 1,
        }];
        let create_pool = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&pool_sizes);
        let pool = check("vkCreateDescriptorPool", unsafe {
            probing.device.create_descriptor_pool(&create_pool, None)
        })?;
        let range = self.probe_range(probe);
        let view = check("vkCreateImageView", unsafe {
            probing.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(handle)
                    .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                    .format(vk::Format::from_raw(view_format as i32))
                    .subresource_range(
                        vk::ImageSubresourceRange::default()
                            .aspect_mask(vk::ImageAspectFlags::from_raw(range.aspect))
                            .base_mip_level(range.base_mip_level)
                            .level_count(range.level_count)
                            .base_array_layer(range.base_array_layer)
                            .layer_count(range.layer_count),
                    ),
                None,
            )
        })?;
        let layouts = [extractor.set_layout()];
        let set = check("vkAllocateDescriptorSets", unsafe {
            probing.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(&layouts),
            )
        })?[0];
        let read_layout = match probe.aspect {
            godray_image::ImageAspect::Color => vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            _ => vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
        };
        let merged = self.probe_transitions(probe, read_layout)?;
        let probing = self.federation.realm(realm);
        let (queue, family) = probing.upload_queue(capture, frame)?;
        let device = &probing.device;
        probing.one_shot(queue, family, |command_buffer| {
            for (range, current) in &merged {
                barrier(
                    device,
                    command_buffer,
                    handle,
                    *current,
                    read_layout,
                    subresource_range(range),
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::SHADER_READ,
                );
            }
            let mut image_info = vk::DescriptorImageInfo::default();
            let mut buffer_info = vk::DescriptorBufferInfo::default();
            let writes = godray_multisample::extract_descriptor_writes(
                set,
                view,
                read_layout,
                staging.buffer,
                &mut image_info,
                &mut buffer_info,
            );
            unsafe { device.update_descriptor_sets(&writes, &[]) };
            for sample in 0..samples {
                extractor
                    .record(
                        device,
                        command_buffer,
                        set,
                        packing,
                        [window.offset[0], window.offset[1]],
                        window.extent[0],
                        window.extent[1],
                        sample,
                        u64::from(sample) * stride,
                    )
                    .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
            }
            let write_barrier = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::HOST_READ);
            unsafe {
                device.cmd_pipeline_barrier(
                    command_buffer,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[write_barrier],
                    &[],
                    &[],
                );
            }
            for (range, current) in merged.iter().rev() {
                barrier(
                    device,
                    command_buffer,
                    handle,
                    read_layout,
                    *current,
                    subresource_range(range),
                    vk::AccessFlags::SHADER_READ,
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                );
            }
            Ok::<(), Error>(())
        })??;
        let data = check("vkMapMemory", unsafe {
            device.map_memory(staging.memory, 0, total, vk::MemoryMapFlags::empty())
        })
        .map(|pointer| unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), total as usize) })
        .map(<[u8]>::to_vec)?;
        let texel = window.element_bytes as usize;
        let values = (0..samples)
            .map(|sample| {
                let start = (u64::from(sample) * stride) as usize;
                data[start..start + texel].to_vec()
            })
            .collect();
        unsafe {
            device.unmap_memory(staging.memory);
            device.destroy_image_view(view, None);
            device.destroy_descriptor_pool(pool, None);
            device.destroy_buffer(staging.buffer, None);
            device.free_memory(staging.memory, None);
        }
        extractor.destroy(device);
        Ok(values)
    }
    fn read_content(
        &mut self,
        capture: &Capture,
        frame: u32,
        resource: ObjectId,
    ) -> Result<ContentSnapshot, Error> {
        let entry = capture
            .objects
            .get(resource)
            .ok_or(Error::MissingObject(resource.raw()))?;
        match &entry.object {
            Object::Buffer(buffer) => {
                let data = if buffer.size == 0 {
                    Vec::new()
                } else {
                    let mut reads = self.read_buffers(
                        capture,
                        frame,
                        &[BufferRange {
                            buffer: resource,
                            offset: 0,
                            size: buffer.size,
                        }],
                    )?;
                    reads.pop().map(|read| read.data).unwrap_or_default()
                };
                Ok(ContentSnapshot {
                    stage: godray_model::vulkan::ContentStage::End,
                    layouts: Vec::new(),
                    content: Content::Buffer {
                        buffer: resource,
                        data,
                    },
                    completeness: Completeness::complete(),
                })
            }
            Object::Image(image) => {
                let template = capture
                    .resource_content(frame, resource)
                    .and_then(|content| content.preferred());
                self.read_live_image(capture, frame, resource, image, template)
            }
            _ => Err(Error::UnsupportedObject {
                id: resource.raw(),
                operation: "content readback",
            }),
        }
    }

    fn read_live_image(
        &mut self,
        capture: &Capture,
        frame: u32,
        id: ObjectId,
        image: &godray_model::vulkan::Image,
        template: Option<&ContentSnapshot>,
    ) -> Result<ContentSnapshot, Error> {
        let emulated = self.scene.emulated_image(id).map(|entry| entry.storage());
        let template_image =
            template
                .filter(|snapshot| snapshot.is_complete())
                .and_then(|snapshot| match &snapshot.content {
                    Content::Image {
                        format,
                        extent,
                        source_samples,
                        samples,
                        layers,
                        ..
                    } => Some((*format, *extent, *source_samples, *samples, layers)),
                    _ => None,
                });
        let (format, extent, source_samples, samples, mut layers) =
            if let Some((template_format, extent, source_samples, samples, template_layers)) =
                template_image
            {
                let format = emulated.unwrap_or(template_format);
                let effective_mips = self
                    .scene
                    .image_mip_levels
                    .get(&id)
                    .copied()
                    .unwrap_or(image.mip_levels);
                let layers = template_layers
                    .iter()
                    .filter(|layer| layer.mip_level < effective_mips)
                    .map(|layer| {
                        let geometry = format
                            .aspect_layout(layer.aspect)
                            .ok_or(Error::UnreadableFormat {
                                id,
                                format: format.name(),
                            })?
                            .geometry(extent, layer.mip_level);
                        Ok(ContentLayer {
                            mip_level: layer.mip_level,
                            array_layer: layer.array_layer,
                            sample: layer.sample,
                            aspect: layer.aspect,
                            row_pitch: geometry.row_bytes,
                            data: Vec::new(),
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                (format, extent, source_samples, samples, layers)
            } else {
                let format = match emulated {
                    Some(format) => format,
                    None => PixelFormat::from_vulkan_code(image.effective_format()).ok_or(
                        Error::UnreadableFormat {
                            id,
                            format: "an unrecognized Vulkan format",
                        },
                    )?,
                };
                let extent = image.extent;
                let source_samples = image.samples.max(1);
                let samples = if source_samples > 1 {
                    ContentSamples::Sampled {
                        samples: source_samples,
                    }
                } else {
                    ContentSamples::Single
                };
                let mut layers = Vec::new();
                for aspect in godray_image::ImageAspect::ALL {
                    let Some(layout) = format.aspect_layout(aspect) else {
                        continue;
                    };
                    let effective_mips = self
                        .scene
                        .image_mip_levels
                        .get(&id)
                        .copied()
                        .unwrap_or(image.mip_levels);
                    for mip in 0..effective_mips {
                        let geometry = layout.geometry(extent, mip);
                        for array in 0..image.array_layers {
                            if source_samples > 1 {
                                for sample in 0..source_samples {
                                    layers.push(ContentLayer {
                                        mip_level: mip,
                                        array_layer: array,
                                        sample,
                                        aspect,
                                        row_pitch: geometry.row_bytes,
                                        data: Vec::new(),
                                    });
                                }
                            } else {
                                layers.push(ContentLayer {
                                    mip_level: mip,
                                    array_layer: array,
                                    sample: 0,
                                    aspect,
                                    row_pitch: geometry.row_bytes,
                                    data: Vec::new(),
                                });
                            }
                        }
                    }
                }
                (format, extent, source_samples, samples, layers)
            };
        if layers.is_empty() {
            return Err(Error::MissingContent(id));
        }
        let layout_layers = image.layout_layers();
        let slice_layers = (layout_layers != image.array_layers).then_some(layout_layers);
        let data = if image.samples > 1 || samples.stored_samples() > 1 || source_samples > 1 {
            self.read_live_image_samples(capture, frame, id, format, extent, &layers)?
        } else {
            self.read_live_image_planes(capture, frame, id, format, extent, &layers, slice_layers)?
        };
        for (layer, data) in layers.iter_mut().zip(data) {
            layer.data = data;
        }
        Ok(ContentSnapshot {
            stage: godray_model::vulkan::ContentStage::End,
            layouts: Vec::new(),
            content: Content::Image {
                image: id,
                format,
                extent,
                source_samples,
                samples,
                layers,
            },
            completeness: Completeness::complete(),
        })
    }

    fn read_live_image_planes(
        &mut self,
        capture: &Capture,
        frame: u32,
        image: ObjectId,
        format: PixelFormat,
        extent: [u32; 3],
        layers: &[ContentLayer],
        slice_layers: Option<u32>,
    ) -> Result<Vec<Vec<u8>>, Error> {
        let mut offsets = Vec::with_capacity(layers.len());
        let mut sizes = Vec::with_capacity(layers.len());
        let mut total = 0u64;
        for layer in layers {
            let geometry = format
                .aspect_layout(layer.aspect)
                .ok_or(Error::UnreadableFormat {
                    id: image,
                    format: format.name(),
                })?
                .geometry(extent, layer.mip_level);
            if geometry.row_bytes != layer.row_pitch {
                return Err(Error::ContentGeometry {
                    id: image,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    aspect: layer.aspect.name(),
                });
            }
            let size = usize::try_from(geometry.bytes()).map_err(|_| {
                Error::UnsupportedCapture(format!(
                    "image #{image} mip {} content exceeds addressable memory",
                    layer.mip_level
                ))
            })?;
            offsets.push(total);
            sizes.push(size);
            total = align(total + geometry.bytes());
        }
        let readback_realm = self.scene.owner(image)?;
        let readback = self.federation.realm(readback_realm);
        let buffer = create_readback_buffer(readback, total.max(1))?;
        let handle = self.scene.image(image)?;
        let mut transitions = Vec::new();
        for layer in layers {
            let scope = SubresourceRange {
                aspect: aspect_flag(layer.aspect),
                base_mip_level: layer.mip_level,
                level_count: 1,
                base_array_layer: layer.array_layer,
                layer_count: slice_layers.unwrap_or(1),
            };
            let found = self.scene.transitions(
                image,
                &scope,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL.as_raw() as u32,
            )?;
            transitions.extend(found);
        }
        let mut merged: Vec<(SubresourceRange, vk::ImageLayout)> = Vec::new();
        for transition in godray_model::vulkan::merge_depth_stencil(transitions) {
            let entry = (transition.range, image_layout(transition.from));
            if merged.contains(&entry) {
                continue;
            }
            merged.push(entry);
        }
        let transitions = merged;
        let (queue, family) = readback.upload_queue(capture, frame)?;
        unsafe {
            readback.one_shot(queue, family, |command_buffer| {
                for (range, current) in &transitions {
                    barrier(
                        &readback.device,
                        command_buffer,
                        handle,
                        *current,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        subresource_range(range),
                        vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                        vk::AccessFlags::TRANSFER_READ,
                    );
                }
                for (layer, offset) in layers.iter().zip(offsets.iter()) {
                    let layout =
                        format
                            .aspect_layout(layer.aspect)
                            .ok_or(Error::UnreadableFormat {
                                id: image,
                                format: format.name(),
                            })?;
                    let geometry = layout.geometry(extent, layer.mip_level);
                    let copy = vk::BufferImageCopy::default()
                        .buffer_offset(*offset)
                        .buffer_row_length(0)
                        .buffer_image_height(0)
                        .image_subresource(
                            vk::ImageSubresourceLayers::default()
                                .aspect_mask(vk::ImageAspectFlags::from_raw(aspect_flag(
                                    layer.aspect,
                                )))
                                .mip_level(layer.mip_level)
                                .base_array_layer(layer.array_layer)
                                .layer_count(1),
                        )
                        .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                        .image_extent(vk::Extent3D {
                            width: geometry.copy_extent[0],
                            height: geometry.copy_extent[1],
                            depth: geometry.copy_extent[2],
                        });
                    readback.device.cmd_copy_image_to_buffer(
                        command_buffer,
                        handle,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        buffer.buffer,
                        &[copy],
                    );
                }
                for (range, current) in transitions.iter().rev() {
                    if *current == vk::ImageLayout::UNDEFINED {
                        continue;
                    }
                    barrier(
                        &readback.device,
                        command_buffer,
                        handle,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        *current,
                        subresource_range(range),
                        vk::AccessFlags::TRANSFER_READ,
                        vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    );
                }
                Ok::<(), Error>(())
            })??;
        }
        let mapped = check("vkMapMemory", unsafe {
            readback
                .device
                .map_memory(buffer.memory, 0, total.max(1), vk::MemoryMapFlags::empty())
        })?;
        let data =
            unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), total as usize) }.to_vec();
        unsafe {
            readback.device.unmap_memory(buffer.memory);
            readback.device.destroy_buffer(buffer.buffer, None);
            readback.device.free_memory(buffer.memory, None);
        }
        Ok(sizes
            .iter()
            .zip(offsets.iter())
            .map(|(size, offset)| data[*offset as usize..*offset as usize + *size].to_vec())
            .collect())
    }

    fn readback_presented(
        &mut self,
        capture: &Capture,
        frame: u32,
    ) -> Result<Option<Readback>, Error> {
        match capture.presented_image(frame) {
            Some(image) => self.readback(capture, frame, image).map(Some),
            None => Ok(None),
        }
    }

    fn readback(
        &mut self,
        capture: &Capture,
        frame: u32,
        image: ObjectId,
    ) -> Result<Readback, Error> {
        let snapshot = self.read_content(capture, frame, image)?;
        let Content::Image {
            format,
            extent,
            layers,
            ..
        } = snapshot.content
        else {
            return Err(Error::UnsupportedObject {
                id: image.raw(),
                operation: "image readback",
            });
        };
        let first = layers.first().ok_or(Error::MissingContent(image))?;
        let mip = format.level_extent(extent, first.mip_level);
        Ok(Readback {
            image,
            width: mip[0],
            height: mip[1],
            format,
            aspect: first.aspect,
            pixels: first.data.clone(),
        })
    }

    fn verify_resources(
        &mut self,
        capture: &Capture,
        frame: u32,
        model: &crate::frame::Frame,
        unordered: &[crate::frame::UnorderedSpan],
        image_compare: Option<godray_image::ImageCompareOptions>,
    ) -> Result<Comparison, Error> {
        self.propagate_nondeterministic(capture);
        let totals = crate::verify::run(
            &self.scene,
            &self.federation,
            capture,
            frame,
            model,
            unordered,
            &self.discarded,
            self.patcher.relocated(),
            &self.nondeterministic,
            &self.frame_resources,
            image_compare,
        )?;
        if totals.resources == 0
            && totals.unordered.is_empty()
            && totals.uncovered == 0
            && totals.uncaptured == 0
        {
            self.warnings.push(
                "the capture holds no resource whose content replay could compare, so replay compared nothing and proves nothing about equality"
                    .to_owned(),
            );
        }
        let compared = totals.compared != 0;
        if !compared {
            self.warnings.push(
                "the capture holds no byte whose value Vulkan defines, so replay compared nothing and proves nothing about equality"
                    .to_owned(),
            );
        }
        let proven = compared
            && totals.unreadable == 0
            && totals.unverified == 0
            && totals.unproven == 0
            && totals.uncovered == 0
            && totals.uncaptured == 0
            && totals.unordered.is_empty();
        Ok(Comparison {
            identical: compared && totals.differing == 0 && totals.unreadable == 0,
            proven,
            total_bytes: totals.compared,
            differing_bytes: totals.differing,
            tolerated_bytes: totals.tolerated,
            images: totals.images,
            unreadable_bytes: totals.unreadable,
            unverified_bytes: totals.unverified,
            unproven_bytes: totals.unproven,
            discarded_bytes: totals.discarded,
            relocated_bytes: totals.relocated,
            nondeterministic_bytes: totals.nondeterministic,
            unordered_bytes: totals.unordered_bytes,
            uncovered_resources: totals.uncovered,
            uncovered_bytes: totals.uncovered_bytes,
            uncaptured_resources: totals.uncaptured,
            uncaptured_bytes: totals.uncaptured_bytes,
            end_only_resources: totals.end_only,
            end_only_bytes: totals.end_only_bytes,
            compared_resources: totals.resources,
            differences: totals.differences.clone(),
            max_difference: totals.max_difference,
            first_difference: totals
                .differences
                .first()
                .map(|difference| (difference.resource, difference.first_difference)),
            unordered: totals.unordered.clone(),
        })
    }

    fn read_live_image_samples(
        &mut self,
        capture: &Capture,
        frame: u32,
        image: ObjectId,
        format: PixelFormat,
        extent: [u32; 3],
        layers: &[ContentLayer],
    ) -> Result<Vec<Vec<u8>>, Error> {
        let extraction = self.federation.realm(self.scene.owner(image)?);
        let mut offsets = Vec::with_capacity(layers.len());
        let mut sizes = Vec::with_capacity(layers.len());
        let mut total = 0u64;
        for layer in layers {
            let packing = godray_multisample::SamplePacking::of(format, layer.aspect).ok_or(
                Error::UnreadableSample {
                    id: image,
                    format: format.name(),
                    aspect: layer.aspect.name(),
                },
            )?;
            let mip = format.level_extent(extent, layer.mip_level);
            let size = packing.padded_plane_bytes(mip[0].max(1), mip[1].max(1));
            let size = usize::try_from(size).map_err(|_| {
                Error::UnsupportedCapture(format!(
                    "image #{image} mip {} content exceeds addressable memory",
                    layer.mip_level
                ))
            })?;
            offsets.push(total);
            sizes.push(size);
            total = align(total + size as u64);
        }
        let buffer = create_extraction_buffer(extraction, total.max(1))?;
        let handle = self.scene.image(image)?;
        let extractor = godray_multisample::Extractor::create(&extraction.device)
            .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
        let pool_sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLED_IMAGE,
                descriptor_count: 512,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: 512,
            },
        ];
        let create_pool = vk::DescriptorPoolCreateInfo::default()
            .max_sets(512)
            .pool_sizes(&pool_sizes);
        let pool = check("vkCreateDescriptorPool", unsafe {
            extraction.device.create_descriptor_pool(&create_pool, None)
        })?;
        let mut views: Vec<vk::ImageView> = Vec::new();
        let mut sets: Vec<vk::DescriptorSet> = Vec::new();
        let mut recordable = Vec::new();
        for (index, layer) in layers.iter().enumerate() {
            let Some(packing) = godray_multisample::SamplePacking::of(format, layer.aspect) else {
                return Err(Error::UnreadableSample {
                    id: image,
                    format: format.name(),
                    aspect: layer.aspect.name(),
                });
            };
            let aspect_flags = vk::ImageAspectFlags::from_raw(aspect_flag(layer.aspect));
            let view_format = match packing {
                godray_multisample::SamplePacking::Color { texel_bytes } => {
                    match godray_multisample::color_view_format(texel_bytes) {
                        Some(bits) => vk::Format::from_raw(bits as i32),
                        None => {
                            return Err(Error::UnreadableSample {
                                id: image,
                                format: format.name(),
                                aspect: layer.aspect.name(),
                            });
                        }
                    }
                }
                _ => vk::Format::from_raw(format.vulkan_code() as i32),
            };
            let view = check("vkCreateImageView", unsafe {
                extraction.device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(handle)
                        .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                        .format(view_format)
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(aspect_flags)
                                .base_mip_level(layer.mip_level)
                                .level_count(1)
                                .base_array_layer(layer.array_layer)
                                .layer_count(1),
                        ),
                    None,
                )
            })?;
            views.push(view);
            let layouts = [extractor.set_layout()];
            let allocate = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&layouts);
            let set = check("vkAllocateDescriptorSets", unsafe {
                extraction.device.allocate_descriptor_sets(&allocate)
            })?[0];
            sets.push(set);
            recordable.push((index, layer, packing, view, set));
        }
        let mut transitions = Vec::new();
        for layer in layers {
            let scope = SubresourceRange {
                aspect: aspect_flag(layer.aspect),
                base_mip_level: layer.mip_level,
                level_count: 1,
                base_array_layer: layer.array_layer,
                layer_count: 1,
            };
            transitions.extend(self.scene.transitions(
                image,
                &scope,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL.as_raw() as u32,
            )?);
        }
        let mut merged: Vec<(SubresourceRange, vk::ImageLayout)> = Vec::new();
        for transition in godray_model::vulkan::merge_depth_stencil(transitions) {
            let entry = (transition.range, image_layout(transition.from));
            if merged.contains(&entry) {
                continue;
            }
            merged.push(entry);
        }
        let transitions = merged;
        let (queue, family) = extraction.upload_queue(capture, frame)?;
        let device = &extraction.device;
        let recorded = unsafe {
            extraction.one_shot(queue, family, |command_buffer| {
                for (range, current) in &transitions {
                    let target = if range.aspect == vk::ImageAspectFlags::COLOR.as_raw() {
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                    } else {
                        vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
                    };
                    barrier(
                        device,
                        command_buffer,
                        handle,
                        *current,
                        target,
                        subresource_range(range),
                        vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                        vk::AccessFlags::SHADER_READ,
                    );
                }
                for (index, layer, packing, view, set) in &recordable {
                    let mut image_info = vk::DescriptorImageInfo::default();
                    let mut buffer_info = vk::DescriptorBufferInfo::default();
                    let writes = godray_multisample::extract_descriptor_writes(
                        *set,
                        *view,
                        if layer.aspect == godray_image::ImageAspect::Color {
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                        } else {
                            vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
                        },
                        buffer.buffer,
                        &mut image_info,
                        &mut buffer_info,
                    );
                    device.update_descriptor_sets(&writes, &[]);
                    let mip = format.level_extent(extent, layer.mip_level);
                    extractor
                        .record(
                            device,
                            command_buffer,
                            *set,
                            *packing,
                            [0, 0],
                            mip[0].max(1),
                            mip[1].max(1),
                            layer.sample,
                            offsets[*index],
                        )
                        .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
                    let write_barrier = vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_WRITE | vk::AccessFlags::HOST_READ,
                        );
                    device.cmd_pipeline_barrier(
                        command_buffer,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::HOST,
                        vk::DependencyFlags::empty(),
                        &[write_barrier],
                        &[],
                        &[],
                    );
                }
                for (range, current) in transitions.iter().rev() {
                    if *current == vk::ImageLayout::UNDEFINED {
                        continue;
                    }
                    let source = if range.aspect == vk::ImageAspectFlags::COLOR.as_raw() {
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                    } else {
                        vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
                    };
                    barrier(
                        device,
                        command_buffer,
                        handle,
                        source,
                        *current,
                        subresource_range(range),
                        vk::AccessFlags::SHADER_READ,
                        vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    );
                }
                Ok::<(), Error>(())
            })?
        };
        for view in views {
            unsafe { device.destroy_image_view(view, None) };
        }
        unsafe { device.destroy_descriptor_pool(pool, None) };
        extractor.destroy(device);
        recorded?;
        let mapped = check("vkMapMemory", unsafe {
            device.map_memory(buffer.memory, 0, total.max(1), vk::MemoryMapFlags::empty())
        })?;
        let data =
            unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), total as usize) }.to_vec();
        unsafe {
            device.unmap_memory(buffer.memory);
            device.destroy_buffer(buffer.buffer, None);
            device.free_memory(buffer.memory, None);
        }
        Ok(sizes
            .iter()
            .zip(offsets.iter())
            .map(|(size, offset)| data[*offset as usize..*offset as usize + *size].to_vec())
            .collect())
    }
}

pub(crate) fn create_extraction_buffer(
    context: &Context,
    size: u64,
) -> Result<ReadbackBuffer, Error> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = check("vkCreateBuffer", unsafe {
        context.device.create_buffer(&info, None)
    })?;
    let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
    let memory_type = context
        .find_memory_type(
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            vk::MemoryPropertyFlags::empty(),
        )
        .ok_or(Error::MemoryType)?;
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type);
    let memory = check("vkAllocateMemory", unsafe {
        context.device.allocate_memory(&allocate, None)
    })?;
    check("vkBindBufferMemory", unsafe {
        context.device.bind_buffer_memory(buffer, memory, 0)
    })?;
    Ok(ReadbackBuffer { buffer, memory })
}

enum HostOp {
    Event(godray_model::vulkan::HostEvent),
    QueryReset(godray_model::vulkan::QueryPoolReset),
}

impl HostOp {
    fn sequence(&self) -> u64 {
        match self {
            Self::Event(event) => event.sequence,
            Self::QueryReset(reset) => reset.sequence,
        }
    }
}

struct Recorded<'a> {
    submission: &'a Submission,
    realm: usize,
    pool: vk::CommandPool,
    buffers: Vec<vk::CommandBuffer>,
    host_writes: bool,
    leading: Vec<SemaphoreSignal>,
}

struct Readback {
    image: ObjectId,
    width: u32,
    height: u32,
    format: PixelFormat,
    aspect: godray_image::ImageAspect,
    pixels: Vec<u8>,
}

impl Readback {
    fn into_image(self) -> ImageReadback {
        ImageReadback {
            image: self.image,
            width: self.width,
            height: self.height,
            format: self.format,
            aspect: self.aspect,
            pixels: self.pixels,
        }
    }
}

pub(crate) struct ReadbackBuffer {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
}

pub(crate) fn create_readback_buffer(
    context: &Context,
    size: u64,
) -> Result<ReadbackBuffer, Error> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_DST)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = check("vkCreateBuffer", unsafe {
        context.device.create_buffer(&info, None)
    })?;
    let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
    let memory_type = context
        .find_memory_type(
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            vk::MemoryPropertyFlags::empty(),
        )
        .ok_or(Error::MemoryType)?;
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size.max(1))
        .memory_type_index(memory_type);
    let memory = check("vkAllocateMemory", unsafe {
        context.device.allocate_memory(&allocate, None)
    })?;
    check("vkBindBufferMemory", unsafe {
        context.device.bind_buffer_memory(buffer, memory, 0)
    })?;
    Ok(ReadbackBuffer { buffer, memory })
}

fn optional_column(values: impl Iterator<Item = Option<u64>>) -> Result<Option<Vec<u64>>, Error> {
    let collected: Vec<Option<u64>> = values.collect();
    let present = collected.iter().filter(|value| value.is_some()).count();
    match present {
        0 => Ok(None),
        count if count == collected.len() => Ok(Some(
            collected
                .into_iter()
                .map(|value| value.expect("godray optional columns are uniform"))
                .collect(),
        )),
        _ => Err(Error::UnsupportedCommand(
            "a vertex buffer binding mixed present and absent sizes or strides, which no Vulkan call can express",
        )),
    }
}

fn offset_values(offsets: &[godray_model::vulkan::Offset2D]) -> Vec<vk::Offset2D> {
    offsets
        .iter()
        .map(|offset| vk::Offset2D {
            x: offset.x,
            y: offset.y,
        })
        .collect()
}

fn rect(area: &godray_model::vulkan::Rect) -> vk::Rect2D {
    vk::Rect2D {
        offset: vk::Offset2D {
            x: area.offset[0],
            y: area.offset[1],
        },
        extent: vk::Extent2D {
            width: area.extent[0],
            height: area.extent[1],
        },
    }
}

fn viewport(viewport: &godray_model::vulkan::Viewport) -> vk::Viewport {
    vk::Viewport {
        x: viewport.x,
        y: viewport.y,
        width: viewport.width,
        height: viewport.height,
        min_depth: viewport.min_depth,
        max_depth: viewport.max_depth,
    }
}

fn scissor(rect: &godray_model::vulkan::Rect) -> vk::Rect2D {
    self::rect(rect)
}

fn buffer_image_copy(region: &godray_model::vulkan::BufferImageCopy) -> vk::BufferImageCopy {
    vk::BufferImageCopy::default()
        .buffer_offset(region.buffer_offset)
        .buffer_row_length(region.buffer_row_length)
        .buffer_image_height(region.buffer_image_height)
        .image_subresource(subresource_layers(&region.image_subresource))
        .image_offset(vk::Offset3D {
            x: region.image_offset[0],
            y: region.image_offset[1],
            z: region.image_offset[2],
        })
        .image_extent(vk::Extent3D {
            width: region.image_extent[0],
            height: region.image_extent[1],
            depth: region.image_extent[2],
        })
}

fn subresource_layers(
    layers: &godray_model::vulkan::SubresourceLayers,
) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers::default()
        .aspect_mask(vk::ImageAspectFlags::from_raw(layers.aspect))
        .mip_level(layers.mip_level)
        .base_array_layer(layers.base_array_layer)
        .layer_count(layers.layer_count)
}

fn image_copy(region: &godray_model::vulkan::ImageCopy) -> vk::ImageCopy {
    vk::ImageCopy {
        src_subresource: subresource_layers(&region.source_subresource),
        src_offset: vk::Offset3D {
            x: region.source_offset[0],
            y: region.source_offset[1],
            z: region.source_offset[2],
        },
        dst_subresource: subresource_layers(&region.destination_subresource),
        dst_offset: vk::Offset3D {
            x: region.destination_offset[0],
            y: region.destination_offset[1],
            z: region.destination_offset[2],
        },
        extent: vk::Extent3D {
            width: region.extent[0],
            height: region.extent[1],
            depth: region.extent[2],
        },
    }
}

fn image_blit(region: &godray_model::vulkan::ImageBlit) -> vk::ImageBlit {
    vk::ImageBlit {
        src_subresource: subresource_layers(&region.source_subresource),
        src_offsets: [
            vk::Offset3D {
                x: region.source_offsets[0][0],
                y: region.source_offsets[0][1],
                z: region.source_offsets[0][2],
            },
            vk::Offset3D {
                x: region.source_offsets[1][0],
                y: region.source_offsets[1][1],
                z: region.source_offsets[1][2],
            },
        ],
        dst_subresource: subresource_layers(&region.destination_subresource),
        dst_offsets: [
            vk::Offset3D {
                x: region.destination_offsets[0][0],
                y: region.destination_offsets[0][1],
                z: region.destination_offsets[0][2],
            },
            vk::Offset3D {
                x: region.destination_offsets[1][0],
                y: region.destination_offsets[1][1],
                z: region.destination_offsets[1][2],
            },
        ],
    }
}

fn rendering_attachment_flags(attachment: &Attachment) -> Option<RenderingAttachmentFlagsInfo> {
    (attachment.flags != 0).then_some(RenderingAttachmentFlagsInfo {
        s_type: 1_000_630_002,
        p_next: std::ptr::null(),
        flags: attachment.flags,
    })
}

fn feedback_loop_node(attachment: &Attachment, supported: bool) -> Option<FeedbackLoopNode> {
    (attachment.feedback_loop && supported).then_some(FeedbackLoopNode {
        s_type: godray_model::vulkan::creation::STRUCTURE_TYPE_ATTACHMENT_FEEDBACK_LOOP_INFO_EXT,
        p_next: std::ptr::null(),
        feedback_loop_enable: 1,
    })
}

fn link_attachment_chain(
    info: &mut vk::RenderingAttachmentInfo<'_>,
    flags: Option<&mut RenderingAttachmentFlagsInfo>,
    feedback: Option<&mut FeedbackLoopNode>,
) {
    let mut next: *const std::ffi::c_void = std::ptr::null();
    if let Some(feedback) = feedback {
        feedback.p_next = next;
        next = std::ptr::from_ref(&*feedback).cast();
    }
    if let Some(flags) = flags {
        flags.p_next = next;
        next = std::ptr::from_ref(&*flags).cast();
    }
    info.p_next = next;
}

#[repr(C)]
struct RenderingAttachmentFlagsInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    flags: u32,
}

#[repr(C)]
struct FeedbackLoopNode {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    feedback_loop_enable: u32,
}

#[repr(C)]
struct ResolveImageModeInfo {
    s_type: i32,
    p_next: *const std::ffi::c_void,
    flags: u32,
    resolve: i32,
    stencil: i32,
}

fn image_resolve_two(region: &godray_model::vulkan::ImageResolve) -> vk::ImageResolve2<'_> {
    vk::ImageResolve2 {
        src_subresource: subresource_layers(&region.source_subresource),
        src_offset: vk::Offset3D {
            x: region.source_offset[0],
            y: region.source_offset[1],
            z: region.source_offset[2],
        },
        dst_subresource: subresource_layers(&region.destination_subresource),
        dst_offset: vk::Offset3D {
            x: region.destination_offset[0],
            y: region.destination_offset[1],
            z: region.destination_offset[2],
        },
        extent: vk::Extent3D {
            width: region.extent[0],
            height: region.extent[1],
            depth: region.extent[2],
        },
        ..Default::default()
    }
}

fn image_resolve(region: &godray_model::vulkan::ImageResolve) -> vk::ImageResolve {
    vk::ImageResolve {
        src_subresource: subresource_layers(&region.source_subresource),
        src_offset: vk::Offset3D {
            x: region.source_offset[0],
            y: region.source_offset[1],
            z: region.source_offset[2],
        },
        dst_subresource: subresource_layers(&region.destination_subresource),
        dst_offset: vk::Offset3D {
            x: region.destination_offset[0],
            y: region.destination_offset[1],
            z: region.destination_offset[2],
        },
        extent: vk::Extent3D {
            width: region.extent[0],
            height: region.extent[1],
            depth: region.extent[2],
        },
    }
}

pub(crate) fn subresource_range(
    range: &godray_model::vulkan::SubresourceRange,
) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::from_raw(range.aspect))
        .base_mip_level(range.base_mip_level)
        .level_count(range.level_count)
        .base_array_layer(range.base_array_layer)
        .layer_count(range.layer_count)
}

pub(crate) fn barrier(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    image: vk::Image,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
    range: vk::ImageSubresourceRange,
    source_access: vk::AccessFlags,
    destination_access: vk::AccessFlags,
) {
    let barrier = vk::ImageMemoryBarrier::default()
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range)
        .src_access_mask(source_access)
        .dst_access_mask(destination_access);
    unsafe {
        device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

fn align(value: u64) -> u64 {
    value.div_ceil(16) * 16
}

fn merge_nondeterministic_spans(spans: &mut Vec<crate::patch::Span>) {
    spans.retain(|span| span.width > 0);
    spans.sort_unstable_by_key(|span| span.offset);
    let mut merged: Vec<crate::patch::Span> = Vec::with_capacity(spans.len());
    for span in spans.drain(..) {
        let span_end = span.offset.saturating_add(span.width);
        match merged.last_mut() {
            Some(last) => {
                let last_end = last.offset.saturating_add(last.width);
                if span.offset <= last_end {
                    last.width = last_end.max(span_end).saturating_sub(last.offset);
                    continue;
                }
                merged.push(span);
            }
            None => merged.push(span),
        }
    }
    *spans = merged;
}

fn push_nondeterministic_span(
    spans: &mut BTreeMap<ObjectId, Vec<crate::patch::Span>>,
    resource: ObjectId,
    offset: u64,
    width: u64,
) -> bool {
    if width == 0 || resource.is_none() {
        return false;
    }
    let end = offset.saturating_add(width);
    let list = spans.entry(resource).or_default();
    if list
        .iter()
        .any(|span| offset >= span.offset && end <= span.offset.saturating_add(span.width))
    {
        return false;
    }
    list.push(crate::patch::Span { offset, width });
    true
}

fn latest_query_results(
    capture: &Capture,
    frame: u32,
) -> std::collections::BTreeMap<(ObjectId, u32), u64> {
    let mut latest: std::collections::BTreeMap<(ObjectId, u32), u64> =
        std::collections::BTreeMap::new();
    for result in &capture.query_results {
        if result.frame_index != frame {
            continue;
        }
        for offset in 0..result.count {
            let query = result.first + offset;
            if !result.available(query) {
                continue;
            }
            let entry = latest.entry((result.pool, query)).or_insert(0);
            if result.sequence >= *entry {
                *entry = result.sequence;
            }
        }
    }
    latest
}

pub(crate) fn acceleration_structure_sizes(
    context: &Context,
    kind: vk::AccelerationStructureTypeKHR,
    info: &vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
    counts: &[u32],
) -> vk::AccelerationStructureBuildSizesInfoKHR<'static> {
    let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
    if kind.as_raw()
        == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
            as i32
    {
        unsafe {
            (context
                .acceleration
                .fp()
                .get_acceleration_structure_build_sizes_khr)(
                context.device.handle(),
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                info,
                std::ptr::null(),
                &mut sizes,
            )
        };
    } else {
        unsafe {
            context.acceleration.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                info,
                counts,
                &mut sizes,
            )
        };
    }
    sizes
}

pub(crate) fn trace(message: &str) {
    static TRACE_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static TRACE_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if !*TRACE_ENABLED.get_or_init(|| std::env::var_os("GODRAY_REPLAY_TRACE").is_some()) {
        return;
    }
    let start = TRACE_START.get_or_init(std::time::Instant::now);
    eprintln!("trace +{:>6}ms {message}", start.elapsed().as_millis());
}

fn range_info(range: &BuildRange) -> vk::AccelerationStructureBuildRangeInfoKHR {
    vk::AccelerationStructureBuildRangeInfoKHR::default()
        .primitive_count(range.primitive_count)
        .primitive_offset(range.primitive_offset)
        .first_vertex(range.first_vertex)
        .transform_offset(range.transform_offset)
}

fn record_micromap_build(
    scene: &mut Scene,
    context: &Context,
    buffer: vk::CommandBuffer,
    build: &godray_model::vulkan::MicromapBuild,
) -> Result<(), Error> {
    let Some(build_command) = context.optional.cmd_build_micromaps else {
        return Err(Error::MissingExtension(
            "VK_EXT_opacity_micromap, which the capture builds a micromap with",
        ));
    };
    let Some(sizes_command) = context.optional.get_micromap_build_sizes else {
        return Err(Error::MissingExtension(
            "VK_EXT_opacity_micromap, which the capture sizes a micromap with",
        ));
    };
    let realm = scene.owner(build.destination)?;
    let destination = scene.micromap(build.destination)?.handle;
    let usage_counts: Vec<vk::MicromapUsageEXT> = build
        .usage_counts
        .iter()
        .map(|usage| {
            vk::MicromapUsageEXT::default()
                .format(usage.format)
                .count(usage.count)
                .subdivision_level(usage.subdivision_level)
        })
        .collect();
    let (usage_pointer, usage_length) = scene.keep_micromap_usage_counts(usage_counts);
    let mut info = vk::MicromapBuildInfoEXT::default()
        .ty(vk::MicromapTypeEXT::from_raw(build.kind as i32))
        .flags(vk::BuildMicromapFlagsEXT::from_raw(build.flags))
        .mode(vk::BuildMicromapModeEXT::from_raw(build.mode as i32))
        .dst_micromap(vk::MicromapEXT::null())
        .data(vk::DeviceOrHostAddressConstKHR {
            device_address: scene.slice_address(&build.data)?,
        })
        .triangle_array(vk::DeviceOrHostAddressConstKHR {
            device_address: scene.slice_address(&build.triangle_array)?,
        })
        .triangle_array_stride(build.triangle_stride);
    if usage_length != 0 {
        info.usage_counts_count = usage_length;
        info.p_usage_counts = usage_pointer;
    }
    let mut sizes = vk::MicromapBuildSizesInfoEXT::default();
    unsafe {
        sizes_command(
            context.device.handle(),
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &info,
            &mut sizes,
        )
    };
    let address = scene.temporary_scratch(context, realm, sizes.build_scratch_size)?;
    info = info
        .dst_micromap(destination)
        .scratch_data(vk::DeviceOrHostAddressKHR {
            device_address: address,
        });
    unsafe { build_command(buffer, 1, &info) };
    Ok(())
}

fn record_acceleration_build(
    scene: &mut Scene,
    context: &Context,
    capture: &Capture,
    buffer: vk::CommandBuffer,
    build: &AccelerationStructureBuild,
    destination: Option<vk::AccelerationStructureKHR>,
) -> Result<(), Error> {
    let realm = scene.owner(build.destination)?;
    let structure = match capture
        .objects
        .get(build.destination)
        .map(|entry| &entry.object)
    {
        Some(Object::AccelerationStructure(structure)) => structure,
        _ => return Err(Error::MissingObject(build.destination.raw())),
    };
    if structure.nv.is_some() {
        if destination.is_some() {
            return Err(Error::UnsupportedCapture(
                "VK_NV_ray_tracing acceleration structure build cannot target a temporary VK_KHR_acceleration_structure"
                    .to_owned(),
            ));
        }
        return record_nv_acceleration_build(scene, context, capture, buffer, build);
    }
    if build.ty == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX
        && !context.has_extension("VK_AMDX_multi_level_acceleration_structure")
    {
        return Err(Error::MissingExtension(
            "VK_AMDX_multi_level_acceleration_structure",
        ));
    }
    let destination = match destination {
        Some(destination) => destination,
        None => scene.acceleration_structure(build.destination)?.handle,
    };
    let kind = vk::AccelerationStructureTypeKHR::from_raw(
        crate::acceleration::build_acceleration_structure_kind(build) as i32,
    );
    let geometries = scene.build_geometry_infos(&build.geometries)?;
    let counts = build.max_primitive_counts();
    let source = match build.source {
        Some(source) => scene.acceleration_structure(source)?.handle,
        None => vk::AccelerationStructureKHR::null(),
    };
    let mut info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .mode(vk::BuildAccelerationStructureModeKHR::from_raw(
            build.mode as i32,
        ))
        .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
            build.flags,
        ))
        .dst_acceleration_structure(destination)
        .geometries(&geometries);
    if source != vk::AccelerationStructureKHR::null() {
        info = info.src_acceleration_structure(source);
    }
    let sizes = acceleration_structure_sizes(context, kind, &info, &counts);
    let address = scene.scratch_allocate(realm, sizes.build_scratch_size)?;
    info = info.scratch_data(vk::DeviceOrHostAddressKHR {
        device_address: address,
    });
    match &build.ranges {
        BuildRanges::Direct(ranges) => {
            let dense = build
                .geometries
                .iter()
                .any(godray_model::vulkan::BuildGeometry::is_dense_geometry_format);
            if kind.as_raw()
                == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
                    as i32
                || dense
            {
                let ranges: [*const vk::AccelerationStructureBuildRangeInfoKHR; 1] =
                    [std::ptr::null()];
                unsafe {
                    (context.acceleration.fp().cmd_build_acceleration_structures_khr)(
                        buffer,
                        1,
                        std::ptr::from_ref(&info),
                        ranges.as_ptr(),
                    );
                }
            } else {
                let ranges = ranges.iter().map(range_info).collect::<Vec<_>>();
                let ranges = [ranges.as_slice()];
                unsafe {
                    context.acceleration.cmd_build_acceleration_structures(
                        buffer,
                        std::slice::from_ref(&info),
                        &ranges,
                    )
                };
            }
        }
        BuildRanges::Indirect {
            indirect,
            max_primitive_counts,
        } => {
            if kind.as_raw()
                == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
                    as i32
            {
                return Err(Error::UnsupportedCapture(format!(
                    "opacity micromap acceleration structure #{} cannot be built indirectly",
                    build.destination
                )));
            }
            if indirect.geometry_count as usize != build.geometries.len()
                || max_primitive_counts.len() != build.geometries.len()
            {
                return Err(Error::UnsupportedCapture(format!(
                    "acceleration structure #{0} was built indirectly with {1} geometries but the capture carries {2}",
                    build.destination,
                    indirect.geometry_count,
                    build.geometries.len()
                )));
            }
            let addresses = [scene.slice_address(&indirect.address)?];
            let strides = [indirect.stride];
            let counts = [max_primitive_counts.as_slice()];
            unsafe {
                context
                    .acceleration
                    .cmd_build_acceleration_structures_indirect(
                        buffer,
                        std::slice::from_ref(&info),
                        &addresses,
                        &strides,
                        &counts,
                    )
            };
        }
    }
    Ok(())
}

fn record_nv_acceleration_build(
    scene: &Scene,
    context: &Context,
    capture: &Capture,
    buffer: vk::CommandBuffer,
    build: &AccelerationStructureBuild,
) -> Result<(), Error> {
    match capture
        .objects
        .get(build.destination)
        .map(|entry| &entry.object)
    {
        Some(Object::AccelerationStructure(structure)) if structure.nv.is_some() => {}
        _ => return Err(Error::MissingObject(build.destination.raw())),
    }
    let destination = scene.acceleration_structure_nv(build.destination)?;
    let source = match build.source {
        Some(source) => scene.acceleration_structure_nv(source)?,
        None => vk::AccelerationStructureNV::null(),
    };
    let direct = build.ranges.direct().ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "acceleration structure #{} was built through VK_NV_ray_tracing with indirect ranges, which the extension does not support",
            build.destination
        ))
    })?;
    if direct.len() != build.geometries.len() {
        return Err(Error::UnsupportedCapture(format!(
            "acceleration structure #{} carries {} geometries but {} ranges",
            build.destination,
            build.geometries.len(),
            direct.len()
        )));
    }
    let top_level = vk::AccelerationStructureTypeKHR::from_raw(
        crate::acceleration::build_acceleration_structure_kind(build) as i32,
    ) == vk::AccelerationStructureTypeKHR::TOP_LEVEL;
    let mut instance_buffer = vk::Buffer::null();
    let mut instance_offset = 0u64;
    let mut instance_count = 0u32;
    let geometries = if top_level {
        let mut found = false;
        for (index, geometry) in build.geometries.iter().enumerate() {
            if let godray_model::vulkan::BuildGeometry::Instances { instances, .. } = geometry {
                let (buffer_handle, offset) = scene.nv_buffer_slice(instances)?;
                instance_buffer = buffer_handle;
                instance_offset = offset;
                instance_count = direct[index].primitive_count;
                found = true;
                break;
            }
        }
        if !found {
            return Err(Error::UnsupportedCapture(format!(
                "top-level acceleration structure #{} has no captured instance geometry",
                build.destination
            )));
        }
        Vec::new()
    } else {
        scene.nv_geometry_infos(&build.geometries, direct)?
    };
    let (scratch_buffer, scratch_offset) = scene.nv_buffer_slice(&build.scratch)?;
    let mut info = vk::AccelerationStructureInfoNV::default()
        .ty(vk::AccelerationStructureTypeKHR::from_raw(
            crate::acceleration::build_acceleration_structure_kind(build) as i32,
        ))
        .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
            build.flags,
        ))
        .instance_count(instance_count);
    if !geometries.is_empty() {
        info = info.geometries(&geometries);
    }
    unsafe {
        context.nv_ray_tracing.cmd_build_acceleration_structure(
            buffer,
            &info,
            instance_buffer,
            instance_offset,
            build.mode == 1,
            destination,
            source,
            scratch_buffer,
            scratch_offset,
        )
    };
    Ok(())
}

pub(crate) fn build_scratch_size(
    scene: &Scene,
    context: &Context,
    capture: &Capture,
    build: &AccelerationStructureBuild,
) -> Result<u64, Error> {
    let Some(Object::AccelerationStructure(structure)) = capture
        .objects
        .get(build.destination)
        .map(|entry| &entry.object)
    else {
        return Ok(0);
    };
    if structure.nv.is_some() {
        return Ok(0);
    }
    let kind = vk::AccelerationStructureTypeKHR::from_raw(
        crate::acceleration::build_acceleration_structure_kind(build) as i32,
    );
    let geometries = scene.build_geometry_infos(&build.geometries)?;
    let counts = build.max_primitive_counts();
    let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
        .ty(kind)
        .flags(vk::BuildAccelerationStructureFlagsKHR::from_raw(
            build.flags,
        ))
        .mode(vk::BuildAccelerationStructureModeKHR::from_raw(
            build.mode as i32,
        ))
        .geometries(&geometries);
    let sizes = acceleration_structure_sizes(context, kind, &info, &counts);
    Ok(crate::object::scratch_align(
        sizes.build_scratch_size.max(1),
    ))
}

fn scratch_requirement(
    scene: &Scene,
    federation: &crate::federation::Federation,
    capture: &Capture,
    prestate: &[(ObjectId, Vec<AccelerationStructureBuild>)],
    scan: &crate::scan::FrameScan,
) -> Result<Vec<(usize, u64)>, Error> {
    let mut totals: BTreeMap<usize, u64> = BTreeMap::new();
    for (_, chain) in prestate {
        let mut largest = 0u64;
        let mut realm = 0usize;
        for build in chain {
            realm = scene.owner(build.destination)?;
            let context = federation.realm(realm);
            largest = largest.max(build_scratch_size(scene, context, capture, build)?);
        }
        if largest != 0 {
            *totals.entry(realm).or_insert(0) = totals
                .get(&realm)
                .copied()
                .unwrap_or(0)
                .saturating_add(largest);
        }
    }
    for events in scan.events().values() {
        let mut used = 0u64;
        let mut largest = 0u64;
        let mut realm = 0usize;
        for event in events {
            match event {
                crate::scan::BuildEvent::Build(builds) => {
                    for build in builds {
                        realm = scene.owner(build.destination)?;
                        let context = federation.realm(realm);
                        let size = build_scratch_size(scene, context, capture, build)?;
                        used = crate::object::scratch_align(used).saturating_add(size);
                        largest = largest.max(used);
                    }
                }
                crate::scan::BuildEvent::Compaction(build) => {
                    realm = scene.owner(build.destination)?;
                    let context = federation.realm(realm);
                    let size = build_scratch_size(scene, context, capture, build)?;
                    used = crate::object::scratch_align(used).saturating_add(size);
                    largest = largest.max(used);
                }
                crate::scan::BuildEvent::Barrier => used = 0,
            }
        }
        if largest != 0 {
            *totals.entry(realm).or_insert(0) = totals
                .get(&realm)
                .copied()
                .unwrap_or(0)
                .saturating_add(largest);
        }
    }
    Ok(totals.into_iter().collect())
}

fn collect_builds(
    capture: &Capture,
    scan: &crate::scan::FrameScan,
) -> Result<HashMap<ObjectId, AccelerationStructureBuild>, Error> {
    let mut builds = HashMap::new();
    for chain in capture.acceleration_builds.values() {
        for build in chain {
            builds.insert(build.destination, build.clone());
        }
    }
    for build in scan.builds() {
        builds.insert(build.destination, build.clone());
    }
    Ok(builds)
}

pub(crate) struct Prestate {
    pub rebuild: Vec<(ObjectId, Vec<AccelerationStructureBuild>)>,
    pub restored: BTreeSet<ObjectId>,
}

fn prestate_order(
    capture: &Capture,
    frame: u32,
    built: &BTreeSet<ObjectId>,
    scan: &crate::scan::FrameScan,
) -> Result<Prestate, Error> {
    let dependencies = crate::scan::acceleration_dependencies(
        capture,
        scan.frame(),
        scan.positioned_builds(),
        scan.write_positions(),
        scan.unpositioned_writers(),
    )?;
    let mut reachable: BTreeSet<ObjectId> = BTreeSet::new();
    let mut walking: Vec<ObjectId> = Vec::new();
    for bindings in capture.descriptor_snapshots.values() {
        for binding in bindings {
            let DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } = &binding.content
            else {
                continue;
            };
            if !acceleration_structure.is_none() && reachable.insert(*acceleration_structure) {
                walking.push(*acceleration_structure);
            }
        }
    }
    for structure in built {
        if reachable.insert(*structure) {
            walking.push(*structure);
        }
    }
    for structure in scan.referenced_structures() {
        if reachable.insert(*structure) {
            walking.push(*structure);
        }
    }
    while let Some(structure) = walking.pop() {
        let Some(needed) = dependencies.get(&structure) else {
            continue;
        };
        for id in needed {
            if reachable.insert(*id) {
                walking.push(*id);
            }
        }
    }
    let mut frame_builds: BTreeMap<ObjectId, Vec<&AccelerationStructureBuild>> = BTreeMap::new();
    for (_, build) in scan.positioned_builds() {
        frame_builds
            .entry(build.destination)
            .or_default()
            .push(build);
    }
    let mut candidates: BTreeMap<ObjectId, Vec<AccelerationStructureBuild>> = BTreeMap::new();
    for (structure, chain) in &capture.acceleration_builds {
        if chain.is_empty()
            || capture.objects.get(*structure).is_none()
            || !reachable.contains(structure)
        {
            continue;
        }
        if built.contains(structure) {
            let builds = frame_builds
                .get(structure)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let first = scan
                .positioned_builds()
                .iter()
                .filter(|(_, build)| build.destination == *structure)
                .min_by_key(|(position, _)| *position)
                .map(|(_, build)| build.mode);
            let updates = first.is_some_and(|mode| mode != 0);
            if !updates {
                continue;
            }
            if chain.len() <= builds.len() {
                return Err(Error::UnsupportedCapture(format!(
                    "acceleration structure #{structure} is updated in the captured frame, but the capture holds no earlier build to restore its prior content from"
                )));
            }
            let prefix = chain[..chain.len() - builds.len()].to_vec();
            candidates.insert(*structure, prefix);
            continue;
        }
        candidates.insert(*structure, chain.clone());
    }
    let mut rebuild: BTreeMap<ObjectId, Vec<AccelerationStructureBuild>> = BTreeMap::new();
    let mut restored: BTreeSet<ObjectId> = BTreeSet::new();
    for (structure, chain) in candidates {
        if crate::scan::acceleration_content_restorable(capture, frame, scan, structure) {
            restored.insert(structure);
        } else {
            rebuild.insert(structure, chain);
        }
    }
    for structure in &reachable {
        if built.contains(structure)
            || rebuild.contains_key(structure)
            || restored.contains(structure)
        {
            continue;
        }
        if crate::scan::acceleration_content_restorable(capture, frame, scan, *structure) {
            restored.insert(*structure);
        }
    }
    for (structure, needed) in &dependencies {
        if !rebuild.contains_key(structure) {
            continue;
        }
        for id in needed {
            if rebuild.contains_key(id) || restored.contains(id) {
                continue;
            }
            let rebuilt = if built.contains(id) {
                "the frame rebuilds it"
            } else {
                "the frame never uses it"
            };
            return Err(Error::UnsupportedCapture(format!(
                "acceleration structure #{structure} was built before the captured frame from #{id}, and {rebuilt}, so replay cannot restore the earlier content"
            )));
        }
    }
    let mut order: Vec<(ObjectId, Vec<AccelerationStructureBuild>)> = Vec::new();
    let mut placed: BTreeSet<ObjectId> = BTreeSet::new();
    let mut ready: BTreeSet<ObjectId> = rebuild
        .keys()
        .copied()
        .filter(|structure| dependencies.get(structure).is_none_or(BTreeSet::is_empty))
        .collect();
    while let Some(structure) = ready.pop_first() {
        placed.insert(structure);
        let Some(chain) = rebuild.get(&structure).cloned() else {
            continue;
        };
        order.push((structure, chain));
        for (candidate, needed) in &dependencies {
            if placed.contains(candidate) || !needed.is_subset(&placed) {
                continue;
            }
            if rebuild.contains_key(candidate) {
                ready.insert(*candidate);
            }
        }
    }
    if order.len() != rebuild.len() {
        return Err(Error::UnsupportedCapture(
            "the pre-frame acceleration structure instances refer to each other in a cycle"
                .to_owned(),
        ));
    }
    Ok(Prestate {
        rebuild: order,
        restored,
    })
}

fn verify_acceleration_structures(
    capture: &Capture,
    scan: &crate::scan::FrameScan,
    prestate: &Prestate,
) -> Result<(), Error> {
    if scan.empty() {
        return Ok(());
    }
    let built = scan.built();
    let prestate_ids: BTreeSet<ObjectId> = prestate
        .rebuild
        .iter()
        .map(|(structure, _)| *structure)
        .collect();
    let available: BTreeSet<ObjectId> = built
        .union(&prestate_ids)
        .chain(prestate.restored.iter())
        .chain(scan.deserialized())
        .copied()
        .collect();
    for bindings in capture.descriptor_snapshots.values() {
        for binding in bindings {
            let DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } = &binding.content
            else {
                continue;
            };
            if acceleration_structure.is_none() || available.contains(acceleration_structure) {
                continue;
            }
            return Err(Error::UnsupportedCapture(format!(
                "descriptor set binding {} uses acceleration structure #{acceleration_structure}, which the capture never built inside its frame or before it",
                binding.binding
            )));
        }
    }
    let addresses = crate::scan::acceleration_addresses(capture);
    for (position, build) in scan.positioned_builds() {
        let stage_for = |buffer: ObjectId| {
            let writes = scan
                .write_positions()
                .get(&buffer)
                .map(Vec::as_slice)
                .unwrap_or_default();
            crate::scan::build_instance_stage(
                writes,
                *position,
                build.destination,
                buffer,
                scan.unpositioned_writers().contains(&buffer),
            )
        };
        for (index, geometry) in build.geometries.iter().enumerate() {
            let BuildGeometry::Instances { .. } = geometry else {
                continue;
            };
            let references = crate::scan::proven_instance_references(
                capture,
                scan.frame(),
                build.destination,
                build,
                index,
                "in the captured frame",
                &stage_for,
            )?;
            for reference in references {
                let Some(id) = addresses.get(&reference).copied() else {
                    if crate::scan::capture_buffer_at_address(capture, reference).is_some() {
                        continue;
                    }
                    return Err(Error::UnsupportedCapture(format!(
                        "an instance in acceleration structure #{} refers to device address {reference:#x}, which the capture never recorded for an acceleration structure, nor inside a buffer",
                        build.destination
                    )));
                };
                if available.contains(&id) {
                    continue;
                }
                return Err(Error::UnsupportedCapture(format!(
                    "an instance in acceleration structure #{} refers to acceleration structure #{id}, which the capture never built inside its frame or before it",
                    build.destination
                )));
            }
        }
    }
    Ok(())
}

fn same_rendering_instance(a: &Command, b: &Command) -> bool {
    let (
        Command::BeginRendering {
            layer_count: a_layers,
            area: a_area,
            view_mask: a_views,
            colors: a_colors,
            depth: a_depth,
            stencil: a_stencil,
            shading_rate: a_rate,
            density_map: a_density,
            tile_shading: a_tile,
            ..
        },
        Command::BeginRendering {
            layer_count: b_layers,
            area: b_area,
            view_mask: b_views,
            colors: b_colors,
            depth: b_depth,
            stencil: b_stencil,
            shading_rate: b_rate,
            density_map: b_density,
            tile_shading: b_tile,
            ..
        },
    ) = (a, b)
    else {
        return false;
    };
    *a_layers == *b_layers
        && a_area.offset == b_area.offset
        && a_area.extent == b_area.extent
        && *a_views == *b_views
        && a_colors.len() == b_colors.len()
        && a_colors
            .iter()
            .zip(b_colors.iter())
            .all(|(left, right)| same_attachment(left, right))
        && a_depth.is_some() == b_depth.is_some()
        && a_stencil.is_some() == b_stencil.is_some()
        && a_depth
            .as_ref()
            .zip(b_depth.as_ref())
            .is_none_or(|(left, right)| same_attachment(left, right))
        && a_stencil
            .as_ref()
            .zip(b_stencil.as_ref())
            .is_none_or(|(left, right)| same_attachment(left, right))
        && a_rate.map(|rate| (rate.view, rate.layout, rate.texel_size))
            == b_rate.map(|rate| (rate.view, rate.layout, rate.texel_size))
        && a_density.map(|rate| (rate.view, rate.layout))
            == b_density.map(|rate| (rate.view, rate.layout))
        && a_tile == b_tile
}

fn same_attachment(a: &Attachment, b: &Attachment) -> bool {
    a.view == b.view
        && a.resolve_view == b.resolve_view
        && a.resolve_mode == b.resolve_mode
        && a.resolve_layout == b.resolve_layout
        && a.layout == b.layout
        && a.load_op == b.load_op
        && a.store_op == b.store_op
}

fn operation_realm(
    federation: &crate::federation::Federation,
    capture: &Capture,
    operation: &crate::schedule::Operation<'_>,
) -> Result<usize, Error> {
    let queue = match operation {
        crate::schedule::Operation::Submit(submission) => submission.queue,
        crate::schedule::Operation::SparseBind(bind) => bind.queue,
    };
    federation.queue_device(capture, queue)
}

fn semaphore_realm(capture: &Capture, semaphore: ObjectId) -> Option<usize> {
    capture
        .objects
        .get(semaphore)
        .and_then(|entry| entry.device)
        .map(|device| device as usize)
}

struct SemaphoreRoute {
    waits: Vec<SemaphoreSignal>,
    signals: Vec<SemaphoreSignal>,
    foreign_signals: Vec<ObjectId>,
    producers: BTreeSet<usize>,
}

fn route_semaphores(
    capture: &Capture,
    realm: usize,
    waits: &[SemaphoreSignal],
    signals: &[SemaphoreSignal],
    exported: &BTreeMap<ObjectId, BTreeSet<usize>>,
) -> SemaphoreRoute {
    let mut route = SemaphoreRoute {
        waits: Vec::new(),
        signals: Vec::new(),
        foreign_signals: Vec::new(),
        producers: BTreeSet::new(),
    };
    for wait in waits {
        let foreign = semaphore_realm(capture, wait.semaphore).filter(|owner| *owner != realm);
        let producers = exported.get(&wait.semaphore);
        if foreign.is_none() && producers.is_none() {
            route.waits.push(*wait);
            continue;
        }
        if let Some(owner) = foreign {
            route.producers.insert(owner);
        }
        if let Some(producers) = producers {
            route.producers.extend(producers.iter().copied());
        }
    }
    for signal in signals {
        if semaphore_realm(capture, signal.semaphore).is_some_and(|owner| owner != realm) {
            route.foreign_signals.push(signal.semaphore);
        } else {
            route.signals.push(*signal);
        }
    }
    route
}

fn buffer_range_size(scene: &Scene, buffer: ObjectId, offset: u64, minimum: u64) -> u64 {
    scene
        .buffer_sizes
        .get(&buffer)
        .copied()
        .map_or(minimum, |size| size.saturating_sub(offset).max(minimum))
}

fn strided_command_span(count: u32, stride: u64, element_bytes: u64) -> u64 {
    match count {
        0 => 0,
        _ => {
            let step = match stride {
                0 => element_bytes,
                value => value,
            };
            u64::from(count - 1)
                .saturating_mul(step)
                .saturating_add(element_bytes)
        }
    }
}

fn query_result_transfer_size(
    capture: &Capture,
    pool: ObjectId,
    count: u32,
    stride: u64,
    flags: u32,
) -> u64 {
    let result_flags = vk::QueryResultFlags::from_raw(flags);
    let packed = match capture.objects.get(pool).map(|entry| &entry.object) {
        Some(Object::QueryPool(query_pool)) if query_pool.result_counters() != 0 => {
            let availability = result_flags.contains(vk::QueryResultFlags::WITH_AVAILABILITY)
                || result_flags.contains(vk::QueryResultFlags::WITH_STATUS_KHR);
            query_pool
                .result_layout(
                    result_flags.contains(vk::QueryResultFlags::TYPE_64),
                    availability,
                )
                .slot()
        }
        _ => 8,
    };
    let step = match stride {
        0 => packed,
        value => value,
    };
    match count {
        0 => 0,
        _ => u64::from(count - 1)
            .saturating_mul(step)
            .saturating_add(packed),
    }
}

fn legacy_stride(stride: u64) -> Result<u32, Error> {
    u32::try_from(stride).map_err(|_| {
        Error::UnsupportedCapture(format!(
            "indirect stride {stride} exceeds the legacy 32-bit command stride"
        ))
    })
}

pub(crate) fn extraction_options(event: u32, depth: u32, frame: u32, validate: bool) -> Options {
    Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
        boundary: Some(Boundary {
            event,
            depth,
            resource: None,
            probe: None,
        }),
        target: None,
        frame: Some(frame),
        variant: None,
        overrides: Default::default(),
        state: Default::default(),
        image_compare: None,
    }
}
