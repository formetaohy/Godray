use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::direct3d::{Box3D, Rect, Viewport};
use crate::error::{Error, Result};

use super::pipeline::ShaderStage;

pub const SYNTHETIC_COMMAND_LIST_MARKER: i32 = 0x4744_4255;

pub fn synthetic_command_list_label(list: ObjectId, restore_state: bool, skip: u32) -> String {
    format!(
        "execute-command-list #{} restore {restore_state}\u{1f}{skip}",
        list.raw()
    )
}

pub fn visible_command_list_label(label: &str) -> &str {
    label.split('\u{1f}').next().unwrap_or(label)
}

pub fn parse_synthetic_command_list_marker(
    label: &str,
    data: i32,
) -> Option<(ObjectId, bool, u32)> {
    if data != SYNTHETIC_COMMAND_LIST_MARKER {
        return None;
    }
    let mut parts = label.split('\u{1f}');
    let head = parts.next()?;
    let skip = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let rest = head.strip_prefix("execute-command-list #")?;
    let (id, restore) = rest.split_once(" restore ")?;
    let id = id.parse().ok()?;
    let restore = match restore {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    Some((ObjectId::from_raw(id), restore, skip))
}

pub fn walk_command_state<S: Clone>(
    commands: &[Command],
    initial: S,
    mut step: impl FnMut(usize, &Command, &mut S),
) -> S {
    let mut state = initial;
    let mut restores: Vec<(usize, S)> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        if restores.last().is_some_and(|(end, _)| *end == index) {
            state = restores
                .pop()
                .expect("restore boundary was just observed")
                .1;
        }
        if let Command::BeginEvent { label, data } = command
            && let Some((_, true, skip)) = parse_synthetic_command_list_marker(label, *data)
        {
            restores.push((index + skip as usize, state.clone()));
        }
        step(index, command, &mut state);
    }
    state
}

fn put_option_object(writer: &mut Writer, value: Option<ObjectId>) {
    match value {
        Some(id) => {
            writer.bool(true);
            writer.u32(id.raw());
        }
        None => writer.bool(false),
    }
}

fn get_option_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    Ok(if reader.bool()? {
        Some(ObjectId::from_raw(reader.u32()?))
    } else {
        None
    })
}

fn put_object_vec(writer: &mut Writer, items: &[Option<ObjectId>]) {
    writer.count(items.len()).expect("object list fits");
    for item in items {
        put_option_object(writer, *item);
    }
}

fn get_object_vec(reader: &mut Reader<'_>) -> Result<Vec<Option<ObjectId>>> {
    crate::codec::get_vec(reader, get_option_object)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBufferSlot {
    pub resource: ObjectId,
    pub offset: u32,
    pub stride: u32,
}

impl VertexBufferSlot {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.resource.raw());
        writer.u32(self.offset);
        writer.u32(self.stride);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            offset: reader.u32()?,
            stride: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOutputTarget {
    pub buffer: ObjectId,
    pub offset: u32,
}

impl StreamOutputTarget {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u32(self.offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            offset: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileCoordinate {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub subresource: u32,
}

impl TileCoordinate {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.x);
        writer.u32(self.y);
        writer.u32(self.z);
        writer.u32(self.subresource);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            x: reader.u32()?,
            y: reader.u32()?,
            z: reader.u32()?,
            subresource: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRegionSize {
    pub num_tiles: u32,
    pub use_box: bool,
    pub width: u32,
    pub height: u16,
    pub depth: u16,
}

impl TileRegionSize {
    pub fn tile_count(self) -> Option<u64> {
        if self.use_box {
            u64::from(self.width)
                .checked_mul(u64::from(self.height))?
                .checked_mul(u64::from(self.depth))
        } else {
            Some(u64::from(self.num_tiles))
        }
    }

    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.num_tiles);
        writer.bool(self.use_box);
        writer.u32(self.width);
        writer.u16(self.height);
        writer.u16(self.depth);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            num_tiles: reader.u32()?,
            use_box: reader.bool()?,
            width: reader.u32()?,
            height: reader.u16()?,
            depth: reader.u16()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileMappingRegion {
    pub start: TileCoordinate,
    pub size: TileRegionSize,
}

impl TileMappingRegion {
    fn encode(self, writer: &mut Writer) {
        self.start.encode(writer);
        self.size.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            start: TileCoordinate::decode(reader)?,
            size: TileRegionSize::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileMappingRange {
    pub flags: u32,
    pub tile_pool_start_offset: u32,
    pub tile_count: u32,
}

impl TileMappingRange {
    fn encode(self, writer: &mut Writer) {
        writer.u32(self.flags);
        writer.u32(self.tile_pool_start_offset);
        writer.u32(self.tile_count);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            tile_pool_start_offset: reader.u32()?,
            tile_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileMappingUpdate {
    pub resource: ObjectId,
    pub regions: Vec<TileMappingRegion>,
    pub tile_pool: Option<ObjectId>,
    pub ranges: Vec<TileMappingRange>,
    pub flags: u32,
}

impl TileMappingUpdate {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.resource.raw());
        crate::codec::put_vec(writer, &self.regions, |writer, region| {
            region.encode(writer);
            Ok(())
        })?;
        put_option_object(writer, self.tile_pool);
        crate::codec::put_vec(writer, &self.ranges, |writer, range| {
            range.encode(writer);
            Ok(())
        })?;
        writer.u32(self.flags);
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            regions: crate::codec::get_vec(reader, TileMappingRegion::decode)?,
            tile_pool: get_option_object(reader)?,
            ranges: crate::codec::get_vec(reader, TileMappingRange::decode)?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileMappingCopy {
    pub destination: ObjectId,
    pub destination_coordinate: TileCoordinate,
    pub source: ObjectId,
    pub source_coordinate: TileCoordinate,
    pub region_size: TileRegionSize,
    pub flags: u32,
}

impl TileMappingCopy {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.destination.raw());
        self.destination_coordinate.encode(writer);
        writer.u32(self.source.raw());
        self.source_coordinate.encode(writer);
        self.region_size.encode(writer);
        writer.u32(self.flags);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            destination: ObjectId::from_raw(reader.u32()?),
            destination_coordinate: TileCoordinate::decode(reader)?,
            source: ObjectId::from_raw(reader.u32()?),
            source_coordinate: TileCoordinate::decode(reader)?,
            region_size: TileRegionSize::decode(reader)?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileOperation {
    Update(TileMappingUpdate),
    Copy(TileMappingCopy),
    Resize { tile_pool: ObjectId, new_size: u64 },
}

impl TileOperation {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Update(update) => {
                writer.u8(0);
                update.encode(writer)?;
            }
            Self::Copy(copy) => {
                writer.u8(1);
                copy.encode(writer);
            }
            Self::Resize {
                tile_pool,
                new_size,
            } => {
                writer.u8(2);
                writer.u32(tile_pool.raw());
                writer.u64(*new_size);
            }
        }
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Update(TileMappingUpdate::decode(reader)?)),
            1 => Ok(Self::Copy(TileMappingCopy::decode(reader)?)),
            2 => Ok(Self::Resize {
                tile_pool: ObjectId::from_raw(reader.u32()?),
                new_size: reader.u64()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d11 tile operation",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    SetInputLayout(Option<ObjectId>),
    SetVertexBuffers {
        start_slot: u32,
        slots: Vec<Option<VertexBufferSlot>>,
    },
    SetIndexBuffer {
        resource: Option<ObjectId>,
        format: u32,
        offset: u32,
    },
    SetPrimitiveTopology(u32),
    SetShader {
        stage: ShaderStage,
        shader: Option<ObjectId>,
        class_instances: Vec<Option<ObjectId>>,
    },
    SetConstantBuffers {
        stage: ShaderStage,
        start_slot: u32,
        buffers: Vec<Option<ObjectId>>,
    },
    SetConstantBufferRanges {
        stage: ShaderStage,
        start_slot: u32,
        buffers: Vec<Option<ObjectId>>,
        first_constants: Vec<u32>,
        num_constants: Vec<u32>,
    },
    SetShaderResources {
        stage: ShaderStage,
        start_slot: u32,
        views: Vec<Option<ObjectId>>,
    },
    SetSamplers {
        stage: ShaderStage,
        start_slot: u32,
        samplers: Vec<Option<ObjectId>>,
    },
    SetUnorderedAccessViews {
        start_slot: u32,
        views: Vec<Option<ObjectId>>,
        initial_counts: Vec<u32>,
    },
    SetRenderTargets {
        render_targets: Vec<Option<ObjectId>>,
        depth_stencil: Option<ObjectId>,
    },
    SetRenderTargetsAndUnorderedAccessViews {
        render_targets: Option<Vec<Option<ObjectId>>>,
        depth_stencil: Option<ObjectId>,
        uav_start_slot: u32,
        uavs: Option<Vec<Option<ObjectId>>>,
        initial_counts: Vec<u32>,
    },
    SetBlendState {
        state: Option<ObjectId>,
        factor: [f32; 4],
        sample_mask: u32,
    },
    SetDepthStencilState {
        state: Option<ObjectId>,
        stencil_ref: u32,
    },
    SetRasterizerState(Option<ObjectId>),
    SetViewports(Vec<Viewport>),
    SetScissorRects(Vec<Rect>),
    ClearRenderTargetView {
        view: ObjectId,
        color: [f32; 4],
    },
    ClearDepthStencilView {
        view: ObjectId,
        flags: u32,
        depth: f32,
        stencil: u8,
    },
    ClearUnorderedAccessViewUint {
        view: ObjectId,
        values: [u32; 4],
    },
    ClearUnorderedAccessViewFloat {
        view: ObjectId,
        values: [f32; 4],
    },
    Draw {
        vertex_count: u32,
        start_vertex: u32,
    },
    DrawIndexed {
        index_count: u32,
        start_index: u32,
        base_vertex: i32,
    },
    DrawInstanced {
        vertex_count_per_instance: u32,
        instance_count: u32,
        start_vertex: u32,
        start_instance: u32,
    },
    DrawIndexedInstanced {
        index_count_per_instance: u32,
        instance_count: u32,
        start_index: u32,
        base_vertex: i32,
        start_instance: u32,
    },
    DrawAuto,
    DrawInstancedIndirect {
        buffer: ObjectId,
        offset: u32,
    },
    DrawIndexedInstancedIndirect {
        buffer: ObjectId,
        offset: u32,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    DispatchIndirect {
        buffer: ObjectId,
        offset: u32,
    },
    SetStreamOutputTargets {
        targets: Vec<Option<StreamOutputTarget>>,
    },
    BeginQuery(ObjectId),
    EndQuery(ObjectId),
    SetPredication {
        predicate: Option<ObjectId>,
        value: bool,
    },
    CopyStructureCount {
        destination: ObjectId,
        destination_offset: u32,
        source: ObjectId,
    },
    CopyResource {
        destination: ObjectId,
        source: ObjectId,
    },
    CopySubresourceRegion {
        destination: ObjectId,
        destination_subresource: u32,
        destination_x: u32,
        destination_y: u32,
        destination_z: u32,
        source: ObjectId,
        source_subresource: u32,
        source_box: Option<Box3D>,
    },
    CopySubresourceRegion1 {
        destination: ObjectId,
        destination_subresource: u32,
        destination_x: u32,
        destination_y: u32,
        destination_z: u32,
        source: ObjectId,
        source_subresource: u32,
        source_box: Option<Box3D>,
        copy_flags: u32,
    },
    UpdateSubresource {
        destination: ObjectId,
        destination_subresource: u32,
        destination_box: Option<Box3D>,
        data: Vec<u8>,
    },
    UpdateSubresource1 {
        destination: ObjectId,
        destination_subresource: u32,
        destination_box: Option<Box3D>,
        data: Vec<u8>,
        copy_flags: u32,
    },
    MapWrite {
        resource: ObjectId,
        subresource: u32,
        map_type: u32,
        data: Vec<u8>,
    },
    ResolveSubresource {
        destination: ObjectId,
        destination_subresource: u32,
        source: ObjectId,
        source_subresource: u32,
        format: u32,
    },
    GenerateMips(ObjectId),
    ClearView {
        view: ObjectId,
        color: [f32; 4],
        rects: Vec<Rect>,
    },
    DiscardResource(ObjectId),
    DiscardView {
        view: ObjectId,
        rects: Vec<Rect>,
    },
    SetResourceMinLOD {
        resource: ObjectId,
        min_lod: f32,
    },
    ExecuteCommandList {
        list: ObjectId,
        restore_state: bool,
    },
    ClearState,
    Flush,
    SwapDeviceContextState {
        state: ObjectId,
        previous: Option<ObjectId>,
    },
    SignalFence {
        fence: ObjectId,
        value: u64,
    },
    WaitFence {
        fence: ObjectId,
        value: u64,
    },
    Flush1 {
        context_type: u32,
    },
    SetHardwareProtectionState {
        enabled: bool,
    },
    UpdateTileMappings {
        update: TileMappingUpdate,
    },
    CopyTileMappings {
        copy: TileMappingCopy,
    },
    CopyTiles {
        tiled_resource: ObjectId,
        tile_region_start: TileCoordinate,
        tile_region_size: TileRegionSize,
        buffer: ObjectId,
        buffer_start_offset: u64,
        flags: u32,
    },
    UpdateTiles {
        destination: ObjectId,
        tile_region_start: TileCoordinate,
        tile_region_size: TileRegionSize,
        data: Vec<u8>,
        flags: u32,
    },
    ResizeTilePool {
        tile_pool: ObjectId,
        new_size: u64,
    },
    TiledResourceBarrier {
        before: Option<ObjectId>,
        after: Option<ObjectId>,
    },
    SetMarker {
        label: String,
        data: i32,
    },
    BeginEvent {
        label: String,
        data: i32,
    },
    EndEvent,
    WriteSubresource {
        resource: ObjectId,
        subresource: u32,
        destination_box: Option<Box3D>,
        data: Vec<u8>,
    },
    AcquireKeyedMutex {
        resource: ObjectId,
        key: u64,
        milliseconds: u32,
    },
    ReleaseKeyedMutex {
        resource: ObjectId,
        key: u64,
    },
    VideoDecoderBeginFrame {
        decoder: ObjectId,
        output_view: ObjectId,
        content_key: Vec<u8>,
    },
    VideoDecoderGetBuffer {
        decoder: ObjectId,
        buffer_type: i32,
    },
    VideoDecoderSubmitBuffers {
        decoder: ObjectId,
        buffers: Vec<crate::d3d11::VideoDecoderBuffer>,
    },
    VideoDecoderReleaseBuffer {
        decoder: ObjectId,
        buffer_type: i32,
    },
    VideoDecoderEndFrame {
        decoder: ObjectId,
    },
    VideoProcessorSetOutputTargetRect {
        processor: ObjectId,
        enable: bool,
        rect: Option<Rect>,
    },
    VideoProcessorSetOutputBackgroundColor {
        processor: ObjectId,
        ycbcr: bool,
        color: crate::d3d11::VideoColor,
    },
    VideoProcessorSetOutputColorSpace {
        processor: ObjectId,
        color_space: u32,
    },
    VideoProcessorSetOutputAlphaFillMode {
        processor: ObjectId,
        mode: i32,
        stream_index: u32,
    },
    VideoProcessorSetOutputConstriction {
        processor: ObjectId,
        enable: bool,
        size: crate::d3d11::VideoSize,
    },
    VideoProcessorSetOutputStereoMode {
        processor: ObjectId,
        enable: bool,
    },
    VideoProcessorSetStreamFrameFormat {
        processor: ObjectId,
        stream: u32,
        format: i32,
    },
    VideoProcessorSetStreamColorSpace {
        processor: ObjectId,
        stream: u32,
        color_space: u32,
    },
    VideoProcessorSetStreamOutputRate {
        processor: ObjectId,
        stream: u32,
        output_rate: i32,
        repeat_frame: bool,
        custom_rate: Option<crate::d3d11::Rational>,
    },
    VideoProcessorSetStreamSourceRect {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        rect: Option<Rect>,
    },
    VideoProcessorSetStreamDestRect {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        rect: Option<Rect>,
    },
    VideoProcessorSetStreamAlpha {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        alpha: f32,
    },
    VideoProcessorSetStreamPalette {
        processor: ObjectId,
        stream: u32,
        entries: Vec<u32>,
    },
    VideoProcessorSetStreamPixelAspectRatio {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        source_rate: Option<crate::d3d11::Rational>,
        destination_rate: Option<crate::d3d11::Rational>,
    },
    VideoProcessorSetStreamLumaKey {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        lower: f32,
        upper: f32,
    },
    VideoProcessorSetStreamStereoFormat {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        format: i32,
        left_view_frame0: bool,
        base_view_frame0: bool,
        flip_mode: i32,
        mono_offset: i32,
    },
    VideoProcessorSetStreamAutoProcessingMode {
        processor: ObjectId,
        stream: u32,
        enable: bool,
    },
    VideoProcessorSetStreamFilter {
        processor: ObjectId,
        stream: u32,
        filter: i32,
        enable: bool,
        level: i32,
    },
    VideoProcessorSetStreamRotation {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        rotation: i32,
    },
    VideoProcessorSetOutputColorSpace1 {
        processor: ObjectId,
        color_space: i32,
    },
    VideoProcessorSetOutputShaderUsage {
        processor: ObjectId,
        shader_usage: bool,
    },
    VideoProcessorSetStreamColorSpace1 {
        processor: ObjectId,
        stream: u32,
        color_space: i32,
    },
    VideoProcessorSetStreamMirror {
        processor: ObjectId,
        stream: u32,
        enable: bool,
        flip_horizontal: bool,
        flip_vertical: bool,
    },
    VideoProcessorBlt {
        processor: ObjectId,
        output_view: ObjectId,
        output_frame: u32,
        streams: Vec<crate::d3d11::VideoProcessorStream>,
    },
    VideoDecoderBeginFrame1 {
        decoder: ObjectId,
        output_view: ObjectId,
        content_key: Vec<u8>,
        histogram_offsets: Vec<u32>,
        histogram_buffers: Vec<Option<ObjectId>>,
    },
    VideoDecoderSubmitBuffers1 {
        decoder: ObjectId,
        buffers: Vec<crate::d3d11::VideoDecoderBuffer1>,
    },
    VideoDecoderSubmitBuffers2 {
        decoder: ObjectId,
        buffers: Vec<crate::d3d11::VideoDecoderBuffer2>,
    },
    VideoDecoderExtension {
        decoder: ObjectId,
        extension: crate::d3d11::VideoDecoderExtension,
    },
    VideoDecoderEnableDownsampling {
        decoder: ObjectId,
        input_color_space: i32,
        output: crate::d3d11::VideoSampleDesc,
        reference_frame_count: u32,
    },
    VideoDecoderUpdateDownsampling {
        decoder: ObjectId,
        output: crate::d3d11::VideoSampleDesc,
    },
    VideoProcessorSetOutputExtension {
        processor: ObjectId,
        guid: [u8; 16],
        data: Vec<u8>,
    },
    VideoProcessorSetStreamExtension {
        processor: ObjectId,
        stream: u32,
        guid: [u8; 16],
        data: Vec<u8>,
    },
    VideoProcessorSetOutputHdrMetadata {
        processor: ObjectId,
        metadata_type: i32,
        data: Vec<u8>,
    },
    VideoProcessorSetStreamHdrMetadata {
        processor: ObjectId,
        stream: u32,
        metadata_type: i32,
        data: Vec<u8>,
    },
    VideoCryptoNegotiateKeyExchange {
        session: ObjectId,
        data: Vec<u8>,
    },
    VideoCryptoEncryptionBlt {
        session: ObjectId,
        source: ObjectId,
        destination: ObjectId,
        iv: Vec<u8>,
    },
    VideoCryptoDecryptionBlt {
        session: ObjectId,
        source: ObjectId,
        destination: ObjectId,
        encrypted_block_info: Option<crate::d3d11::EncryptedBlockInfo>,
        content_key: Vec<u8>,
        iv: Vec<u8>,
    },
    VideoCryptoStartSessionKeyRefresh {
        session: ObjectId,
        random_number_size: u32,
    },
    VideoCryptoFinishSessionKeyRefresh {
        session: ObjectId,
    },
    VideoCryptoGetEncryptionBltKey {
        session: ObjectId,
        key_size: u32,
    },
    VideoAuthNegotiateKeyExchange {
        channel: ObjectId,
        data: Vec<u8>,
    },
    VideoAuthQuery {
        channel: ObjectId,
        input: Vec<u8>,
        output_size: u32,
    },
    VideoAuthConfigure {
        channel: ObjectId,
        input: Vec<u8>,
    },
}

fn put_box(writer: &mut Writer, value: Option<Box3D>) {
    match value {
        Some(rect) => {
            writer.bool(true);
            rect.encode(writer);
        }
        None => writer.bool(false),
    }
}

fn get_box(reader: &mut Reader<'_>) -> Result<Option<Box3D>> {
    Ok(if reader.bool()? {
        Some(Box3D::decode(reader)?)
    } else {
        None
    })
}

fn put_u32_array<const N: usize>(writer: &mut Writer, values: [u32; N]) {
    for value in values {
        writer.u32(value);
    }
}

fn get_u32_array<const N: usize>(reader: &mut Reader<'_>) -> Result<[u32; N]> {
    let mut values = [0u32; N];
    for value in &mut values {
        *value = reader.u32()?;
    }
    Ok(values)
}

fn put_f32_array<const N: usize>(writer: &mut Writer, values: [f32; N]) {
    for value in values {
        writer.f32(value);
    }
}

fn get_f32_array<const N: usize>(reader: &mut Reader<'_>) -> Result<[f32; N]> {
    let mut values = [0f32; N];
    for value in &mut values {
        *value = reader.f32()?;
    }
    Ok(values)
}

fn put_u32_vec(writer: &mut Writer, values: &[u32]) {
    writer.count(values.len()).expect("value list fits");
    for value in values {
        writer.u32(*value);
    }
}

fn get_u32_vec(reader: &mut Reader<'_>) -> Result<Vec<u32>> {
    crate::codec::get_vec(reader, |reader| Ok(reader.u32()?))
}

fn put_rects(writer: &mut Writer, rects: &[Rect]) -> Result<()> {
    writer.count(rects.len())?;
    for rect in rects {
        rect.encode(writer);
    }
    Ok(())
}

fn get_rects(reader: &mut Reader<'_>) -> Result<Vec<Rect>> {
    crate::codec::get_vec(reader, Rect::decode)
}

impl Command {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::SetInputLayout(layout) => {
                writer.u8(0);
                put_option_object(writer, *layout);
            }
            Self::SetVertexBuffers { start_slot, slots } => {
                writer.u8(1);
                writer.u32(*start_slot);
                crate::codec::put_vec(writer, slots, |writer, slot| {
                    match slot {
                        Some(slot) => {
                            writer.bool(true);
                            slot.encode(writer);
                        }
                        None => writer.bool(false),
                    }
                    Ok(())
                })?;
            }
            Self::SetIndexBuffer {
                resource,
                format,
                offset,
            } => {
                writer.u8(2);
                put_option_object(writer, *resource);
                writer.u32(*format);
                writer.u32(*offset);
            }
            Self::SetPrimitiveTopology(topology) => {
                writer.u8(3);
                writer.u32(*topology);
            }
            Self::SetShader {
                stage,
                shader,
                class_instances,
            } => {
                writer.u8(4);
                writer.u8(stage.code());
                put_option_object(writer, *shader);
                put_object_vec(writer, class_instances);
            }
            Self::SetConstantBuffers {
                stage,
                start_slot,
                buffers,
            } => {
                writer.u8(5);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, buffers);
            }
            Self::SetConstantBufferRanges {
                stage,
                start_slot,
                buffers,
                first_constants,
                num_constants,
            } => {
                writer.u8(6);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, buffers);
                put_u32_vec(writer, first_constants);
                put_u32_vec(writer, num_constants);
            }
            Self::SetShaderResources {
                stage,
                start_slot,
                views,
            } => {
                writer.u8(7);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, views);
            }
            Self::SetSamplers {
                stage,
                start_slot,
                samplers,
            } => {
                writer.u8(8);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, samplers);
            }
            Self::SetUnorderedAccessViews {
                start_slot,
                views,
                initial_counts,
            } => {
                writer.u8(9);
                writer.u32(*start_slot);
                put_object_vec(writer, views);
                put_u32_vec(writer, initial_counts);
            }
            Self::SetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                writer.u8(10);
                put_object_vec(writer, render_targets);
                put_option_object(writer, *depth_stencil);
            }
            Self::SetRenderTargetsAndUnorderedAccessViews {
                render_targets,
                depth_stencil,
                uav_start_slot,
                uavs,
                initial_counts,
            } => {
                writer.u8(11);
                match render_targets {
                    Some(render_targets) => {
                        writer.bool(true);
                        put_object_vec(writer, render_targets);
                        put_option_object(writer, *depth_stencil);
                    }
                    None => {
                        writer.bool(false);
                        put_option_object(writer, *depth_stencil);
                    }
                }
                writer.u32(*uav_start_slot);
                match uavs {
                    Some(uavs) => {
                        writer.bool(true);
                        put_object_vec(writer, uavs);
                        put_u32_vec(writer, initial_counts);
                    }
                    None => {
                        writer.bool(false);
                        put_u32_vec(writer, initial_counts);
                    }
                }
            }
            Self::SetBlendState {
                state,
                factor,
                sample_mask,
            } => {
                writer.u8(12);
                put_option_object(writer, *state);
                put_f32_array(writer, *factor);
                writer.u32(*sample_mask);
            }
            Self::SetDepthStencilState { state, stencil_ref } => {
                writer.u8(13);
                put_option_object(writer, *state);
                writer.u32(*stencil_ref);
            }
            Self::SetRasterizerState(state) => {
                writer.u8(14);
                put_option_object(writer, *state);
            }
            Self::SetViewports(viewports) => {
                writer.u8(15);
                crate::codec::put_vec(writer, viewports, |writer, viewport| {
                    viewport.encode(writer);
                    Ok(())
                })?;
            }
            Self::SetScissorRects(rects) => {
                writer.u8(16);
                put_rects(writer, rects)?;
            }
            Self::ClearRenderTargetView { view, color } => {
                writer.u8(17);
                writer.u32(view.raw());
                put_f32_array(writer, *color);
            }
            Self::ClearDepthStencilView {
                view,
                flags,
                depth,
                stencil,
            } => {
                writer.u8(18);
                writer.u32(view.raw());
                writer.u32(*flags);
                writer.f32(*depth);
                writer.u8(*stencil);
            }
            Self::ClearUnorderedAccessViewUint { view, values } => {
                writer.u8(19);
                writer.u32(view.raw());
                put_u32_array(writer, *values);
            }
            Self::ClearUnorderedAccessViewFloat { view, values } => {
                writer.u8(20);
                writer.u32(view.raw());
                put_f32_array(writer, *values);
            }
            Self::Draw {
                vertex_count,
                start_vertex,
            } => {
                writer.u8(21);
                writer.u32(*vertex_count);
                writer.u32(*start_vertex);
            }
            Self::DrawIndexed {
                index_count,
                start_index,
                base_vertex,
            } => {
                writer.u8(22);
                writer.u32(*index_count);
                writer.u32(*start_index);
                writer.i32(*base_vertex);
            }
            Self::DrawInstanced {
                vertex_count_per_instance,
                instance_count,
                start_vertex,
                start_instance,
            } => {
                writer.u8(23);
                writer.u32(*vertex_count_per_instance);
                writer.u32(*instance_count);
                writer.u32(*start_vertex);
                writer.u32(*start_instance);
            }
            Self::DrawIndexedInstanced {
                index_count_per_instance,
                instance_count,
                start_index,
                base_vertex,
                start_instance,
            } => {
                writer.u8(24);
                writer.u32(*index_count_per_instance);
                writer.u32(*instance_count);
                writer.u32(*start_index);
                writer.i32(*base_vertex);
                writer.u32(*start_instance);
            }
            Self::DrawAuto => writer.u8(25),
            Self::DrawInstancedIndirect { buffer, offset } => {
                writer.u8(26);
                writer.u32(buffer.raw());
                writer.u32(*offset);
            }
            Self::DrawIndexedInstancedIndirect { buffer, offset } => {
                writer.u8(27);
                writer.u32(buffer.raw());
                writer.u32(*offset);
            }
            Self::Dispatch { x, y, z } => {
                writer.u8(28);
                writer.u32(*x);
                writer.u32(*y);
                writer.u32(*z);
            }
            Self::DispatchIndirect { buffer, offset } => {
                writer.u8(29);
                writer.u32(buffer.raw());
                writer.u32(*offset);
            }
            Self::SetStreamOutputTargets { targets } => {
                writer.u8(30);
                crate::codec::put_vec(writer, targets, |writer, target| {
                    match target {
                        Some(target) => {
                            writer.bool(true);
                            target.encode(writer);
                        }
                        None => writer.bool(false),
                    }
                    Ok(())
                })?;
            }
            Self::BeginQuery(query) => {
                writer.u8(31);
                writer.u32(query.raw());
            }
            Self::EndQuery(query) => {
                writer.u8(32);
                writer.u32(query.raw());
            }
            Self::SetPredication { predicate, value } => {
                writer.u8(33);
                put_option_object(writer, *predicate);
                writer.bool(*value);
            }
            Self::CopyStructureCount {
                destination,
                destination_offset,
                source,
            } => {
                writer.u8(34);
                writer.u32(destination.raw());
                writer.u32(*destination_offset);
                writer.u32(source.raw());
            }
            Self::CopyResource {
                destination,
                source,
            } => {
                writer.u8(35);
                writer.u32(destination.raw());
                writer.u32(source.raw());
            }
            Self::CopySubresourceRegion {
                destination,
                destination_subresource,
                destination_x,
                destination_y,
                destination_z,
                source,
                source_subresource,
                source_box,
            } => {
                writer.u8(36);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(*destination_z);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                put_box(writer, *source_box);
            }
            Self::CopySubresourceRegion1 {
                destination,
                destination_subresource,
                destination_x,
                destination_y,
                destination_z,
                source,
                source_subresource,
                source_box,
                copy_flags,
            } => {
                writer.u8(37);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(*destination_z);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                put_box(writer, *source_box);
                writer.u32(*copy_flags);
            }
            Self::UpdateSubresource {
                destination,
                destination_subresource,
                destination_box,
                data,
            } => {
                writer.u8(38);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                put_box(writer, *destination_box);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::UpdateSubresource1 {
                destination,
                destination_subresource,
                destination_box,
                data,
                copy_flags,
            } => {
                writer.u8(39);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                put_box(writer, *destination_box);
                writer.u32(*copy_flags);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::MapWrite {
                resource,
                subresource,
                map_type,
                data,
            } => {
                writer.u8(40);
                writer.u32(resource.raw());
                writer.u32(*subresource);
                writer.u32(*map_type);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::ResolveSubresource {
                destination,
                destination_subresource,
                source,
                source_subresource,
                format,
            } => {
                writer.u8(41);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                writer.u32(*format);
            }
            Self::GenerateMips(view) => {
                writer.u8(42);
                writer.u32(view.raw());
            }
            Self::ClearView { view, color, rects } => {
                writer.u8(43);
                writer.u32(view.raw());
                put_f32_array(writer, *color);
                put_rects(writer, rects)?;
            }
            Self::DiscardResource(resource) => {
                writer.u8(44);
                writer.u32(resource.raw());
            }
            Self::DiscardView { view, rects } => {
                writer.u8(45);
                writer.u32(view.raw());
                put_rects(writer, rects)?;
            }
            Self::SetResourceMinLOD { resource, min_lod } => {
                writer.u8(46);
                writer.u32(resource.raw());
                writer.f32(*min_lod);
            }
            Self::ExecuteCommandList {
                list,
                restore_state,
            } => {
                writer.u8(47);
                writer.u32(list.raw());
                writer.bool(*restore_state);
            }
            Self::ClearState => writer.u8(48),
            Self::Flush => writer.u8(49),
            Self::SwapDeviceContextState { state, previous } => {
                writer.u8(50);
                writer.u32(state.raw());
                put_option_object(writer, *previous);
            }
            Self::SignalFence { fence, value } => {
                writer.u8(51);
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::WaitFence { fence, value } => {
                writer.u8(52);
                writer.u32(fence.raw());
                writer.u64(*value);
            }
            Self::Flush1 { context_type } => {
                writer.u8(53);
                writer.u32(*context_type);
            }
            Self::SetHardwareProtectionState { enabled } => {
                writer.u8(54);
                writer.bool(*enabled);
            }
            Self::UpdateTileMappings { update } => {
                writer.u8(55);
                update.encode(writer)?;
            }
            Self::CopyTileMappings { copy } => {
                writer.u8(56);
                copy.encode(writer);
            }
            Self::CopyTiles {
                tiled_resource,
                tile_region_start,
                tile_region_size,
                buffer,
                buffer_start_offset,
                flags,
            } => {
                writer.u8(57);
                writer.u32(tiled_resource.raw());
                tile_region_start.encode(writer);
                tile_region_size.encode(writer);
                writer.u32(buffer.raw());
                writer.u64(*buffer_start_offset);
                writer.u32(*flags);
            }
            Self::UpdateTiles {
                destination,
                tile_region_start,
                tile_region_size,
                data,
                flags,
            } => {
                writer.u8(58);
                writer.u32(destination.raw());
                tile_region_start.encode(writer);
                tile_region_size.encode(writer);
                writer.count(data.len())?;
                writer.bytes(data);
                writer.u32(*flags);
            }
            Self::ResizeTilePool {
                tile_pool,
                new_size,
            } => {
                writer.u8(59);
                writer.u32(tile_pool.raw());
                writer.u64(*new_size);
            }
            Self::TiledResourceBarrier { before, after } => {
                writer.u8(60);
                put_option_object(writer, *before);
                put_option_object(writer, *after);
            }
            Self::SetMarker { label, data } => {
                writer.u8(61);
                writer.string(label)?;
                writer.i32(*data);
            }
            Self::BeginEvent { label, data } => {
                writer.u8(62);
                writer.string(label)?;
                writer.i32(*data);
            }
            Self::EndEvent => writer.u8(63),
            Self::WriteSubresource {
                resource,
                subresource,
                destination_box,
                data,
            } => {
                writer.u8(64);
                writer.u32(resource.raw());
                writer.u32(*subresource);
                put_box(writer, *destination_box);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::AcquireKeyedMutex {
                resource,
                key,
                milliseconds,
            } => {
                writer.u8(65);
                writer.u32(resource.raw());
                writer.u64(*key);
                writer.u32(*milliseconds);
            }
            Self::ReleaseKeyedMutex { resource, key } => {
                writer.u8(66);
                writer.u32(resource.raw());
                writer.u64(*key);
            }
            Self::VideoDecoderBeginFrame {
                decoder,
                output_view,
                content_key,
            } => {
                writer.u8(67);
                writer.u32(decoder.raw());
                writer.u32(output_view.raw());
                writer.count(content_key.len())?;
                writer.bytes(content_key);
            }
            Self::VideoDecoderGetBuffer {
                decoder,
                buffer_type,
            } => {
                writer.u8(68);
                writer.u32(decoder.raw());
                writer.i32(*buffer_type);
            }
            Self::VideoDecoderSubmitBuffers { decoder, buffers } => {
                writer.u8(69);
                writer.u32(decoder.raw());
                crate::codec::put_vec(writer, buffers, |writer, buffer| {
                    super::video::encode_buffer(writer, buffer)
                })?;
            }
            Self::VideoDecoderReleaseBuffer {
                decoder,
                buffer_type,
            } => {
                writer.u8(70);
                writer.u32(decoder.raw());
                writer.i32(*buffer_type);
            }
            Self::VideoDecoderEndFrame { decoder } => {
                writer.u8(71);
                writer.u32(decoder.raw());
            }
            Self::VideoProcessorSetOutputTargetRect {
                processor,
                enable,
                rect,
            } => {
                writer.u8(72);
                writer.u32(processor.raw());
                writer.bool(*enable);
                super::video::encode_rect(writer, *rect);
            }
            Self::VideoProcessorSetOutputBackgroundColor {
                processor,
                ycbcr,
                color,
            } => {
                writer.u8(73);
                writer.u32(processor.raw());
                writer.bool(*ycbcr);
                super::video::encode_color(writer, *color);
            }
            Self::VideoProcessorSetOutputColorSpace {
                processor,
                color_space,
            } => {
                writer.u8(74);
                writer.u32(processor.raw());
                writer.u32(*color_space);
            }
            Self::VideoProcessorSetOutputAlphaFillMode {
                processor,
                mode,
                stream_index,
            } => {
                writer.u8(75);
                writer.u32(processor.raw());
                writer.i32(*mode);
                writer.u32(*stream_index);
            }
            Self::VideoProcessorSetOutputConstriction {
                processor,
                enable,
                size,
            } => {
                writer.u8(76);
                writer.u32(processor.raw());
                writer.bool(*enable);
                super::video::encode_size(writer, *size);
            }
            Self::VideoProcessorSetOutputStereoMode { processor, enable } => {
                writer.u8(77);
                writer.u32(processor.raw());
                writer.bool(*enable);
            }
            Self::VideoProcessorSetStreamFrameFormat {
                processor,
                stream,
                format,
            } => {
                writer.u8(78);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.i32(*format);
            }
            Self::VideoProcessorSetStreamColorSpace {
                processor,
                stream,
                color_space,
            } => {
                writer.u8(79);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.u32(*color_space);
            }
            Self::VideoProcessorSetStreamOutputRate {
                processor,
                stream,
                output_rate,
                repeat_frame,
                custom_rate,
            } => {
                writer.u8(80);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.i32(*output_rate);
                writer.bool(*repeat_frame);
                super::video::encode_optional_rational(writer, *custom_rate);
            }
            Self::VideoProcessorSetStreamSourceRect {
                processor,
                stream,
                enable,
                rect,
            } => {
                writer.u8(81);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                super::video::encode_rect(writer, *rect);
            }
            Self::VideoProcessorSetStreamDestRect {
                processor,
                stream,
                enable,
                rect,
            } => {
                writer.u8(82);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                super::video::encode_rect(writer, *rect);
            }
            Self::VideoProcessorSetStreamAlpha {
                processor,
                stream,
                enable,
                alpha,
            } => {
                writer.u8(83);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                writer.f32(*alpha);
            }
            Self::VideoProcessorSetStreamPalette {
                processor,
                stream,
                entries,
            } => {
                writer.u8(84);
                writer.u32(processor.raw());
                writer.u32(*stream);
                put_u32_vec(writer, entries);
            }
            Self::VideoProcessorSetStreamPixelAspectRatio {
                processor,
                stream,
                enable,
                source_rate,
                destination_rate,
            } => {
                writer.u8(85);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                super::video::encode_optional_rational(writer, *source_rate);
                super::video::encode_optional_rational(writer, *destination_rate);
            }
            Self::VideoProcessorSetStreamLumaKey {
                processor,
                stream,
                enable,
                lower,
                upper,
            } => {
                writer.u8(86);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                writer.f32(*lower);
                writer.f32(*upper);
            }
            Self::VideoProcessorSetStreamStereoFormat {
                processor,
                stream,
                enable,
                format,
                left_view_frame0,
                base_view_frame0,
                flip_mode,
                mono_offset,
            } => {
                writer.u8(87);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                writer.i32(*format);
                writer.bool(*left_view_frame0);
                writer.bool(*base_view_frame0);
                writer.i32(*flip_mode);
                writer.i32(*mono_offset);
            }
            Self::VideoProcessorSetStreamAutoProcessingMode {
                processor,
                stream,
                enable,
            } => {
                writer.u8(88);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
            }
            Self::VideoProcessorSetStreamFilter {
                processor,
                stream,
                filter,
                enable,
                level,
            } => {
                writer.u8(89);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.i32(*filter);
                writer.bool(*enable);
                writer.i32(*level);
            }
            Self::VideoProcessorSetStreamRotation {
                processor,
                stream,
                enable,
                rotation,
            } => {
                writer.u8(90);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                writer.i32(*rotation);
            }
            Self::VideoProcessorSetOutputColorSpace1 {
                processor,
                color_space,
            } => {
                writer.u8(91);
                writer.u32(processor.raw());
                writer.i32(*color_space);
            }
            Self::VideoProcessorSetOutputShaderUsage {
                processor,
                shader_usage,
            } => {
                writer.u8(92);
                writer.u32(processor.raw());
                writer.bool(*shader_usage);
            }
            Self::VideoProcessorSetStreamColorSpace1 {
                processor,
                stream,
                color_space,
            } => {
                writer.u8(93);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.i32(*color_space);
            }
            Self::VideoProcessorSetStreamMirror {
                processor,
                stream,
                enable,
                flip_horizontal,
                flip_vertical,
            } => {
                writer.u8(94);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bool(*enable);
                writer.bool(*flip_horizontal);
                writer.bool(*flip_vertical);
            }
            Self::VideoProcessorBlt {
                processor,
                output_view,
                output_frame,
                streams,
            } => {
                writer.u8(95);
                writer.u32(processor.raw());
                writer.u32(output_view.raw());
                writer.u32(*output_frame);
                crate::codec::put_vec(writer, streams, |writer, stream| {
                    super::video::encode_stream(writer, stream);
                    Ok(())
                })?;
            }
            Self::VideoDecoderBeginFrame1 {
                decoder,
                output_view,
                content_key,
                histogram_offsets,
                histogram_buffers,
            } => {
                writer.u8(96);
                writer.u32(decoder.raw());
                writer.u32(output_view.raw());
                writer.count(content_key.len())?;
                writer.bytes(content_key);
                put_u32_vec(writer, histogram_offsets);
                put_object_vec(writer, histogram_buffers);
            }
            Self::VideoDecoderSubmitBuffers1 { decoder, buffers } => {
                writer.u8(97);
                writer.u32(decoder.raw());
                crate::codec::put_vec(writer, buffers, |writer, buffer| {
                    super::video::encode_buffer1(writer, buffer)
                })?;
            }
            Self::VideoDecoderSubmitBuffers2 { decoder, buffers } => {
                writer.u8(98);
                writer.u32(decoder.raw());
                crate::codec::put_vec(writer, buffers, |writer, buffer| {
                    super::video::encode_buffer2(writer, buffer)
                })?;
            }
            Self::VideoDecoderExtension { decoder, extension } => {
                writer.u8(99);
                writer.u32(decoder.raw());
                super::video::encode_decoder_extension(writer, extension)?;
            }
            Self::VideoDecoderEnableDownsampling {
                decoder,
                input_color_space,
                output,
                reference_frame_count,
            } => {
                writer.u8(100);
                writer.u32(decoder.raw());
                writer.i32(*input_color_space);
                super::video::encode_sample_desc(writer, *output);
                writer.u32(*reference_frame_count);
            }
            Self::VideoDecoderUpdateDownsampling { decoder, output } => {
                writer.u8(101);
                writer.u32(decoder.raw());
                super::video::encode_sample_desc(writer, *output);
            }
            Self::VideoProcessorSetOutputExtension {
                processor,
                guid,
                data,
            } => {
                writer.u8(102);
                writer.u32(processor.raw());
                writer.bytes(guid);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoProcessorSetStreamExtension {
                processor,
                stream,
                guid,
                data,
            } => {
                writer.u8(103);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.bytes(guid);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoProcessorSetOutputHdrMetadata {
                processor,
                metadata_type,
                data,
            } => {
                writer.u8(104);
                writer.u32(processor.raw());
                writer.i32(*metadata_type);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoProcessorSetStreamHdrMetadata {
                processor,
                stream,
                metadata_type,
                data,
            } => {
                writer.u8(105);
                writer.u32(processor.raw());
                writer.u32(*stream);
                writer.i32(*metadata_type);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoCryptoNegotiateKeyExchange { session, data } => {
                writer.u8(106);
                writer.u32(session.raw());
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoCryptoEncryptionBlt {
                session,
                source,
                destination,
                iv,
            } => {
                writer.u8(107);
                writer.u32(session.raw());
                writer.u32(source.raw());
                writer.u32(destination.raw());
                writer.count(iv.len())?;
                writer.bytes(iv);
            }
            Self::VideoCryptoDecryptionBlt {
                session,
                source,
                destination,
                encrypted_block_info,
                content_key,
                iv,
            } => {
                writer.u8(108);
                writer.u32(session.raw());
                writer.u32(source.raw());
                writer.u32(destination.raw());
                match encrypted_block_info {
                    Some(info) => {
                        writer.bool(true);
                        super::video::encode_encrypted_block_info(writer, *info);
                    }
                    None => writer.bool(false),
                }
                writer.count(content_key.len())?;
                writer.bytes(content_key);
                writer.count(iv.len())?;
                writer.bytes(iv);
            }
            Self::VideoCryptoStartSessionKeyRefresh {
                session,
                random_number_size,
            } => {
                writer.u8(109);
                writer.u32(session.raw());
                writer.u32(*random_number_size);
            }
            Self::VideoCryptoFinishSessionKeyRefresh { session } => {
                writer.u8(110);
                writer.u32(session.raw());
            }
            Self::VideoCryptoGetEncryptionBltKey { session, key_size } => {
                writer.u8(111);
                writer.u32(session.raw());
                writer.u32(*key_size);
            }
            Self::VideoAuthNegotiateKeyExchange { channel, data } => {
                writer.u8(112);
                writer.u32(channel.raw());
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::VideoAuthQuery {
                channel,
                input,
                output_size,
            } => {
                writer.u8(113);
                writer.u32(channel.raw());
                writer.count(input.len())?;
                writer.bytes(input);
                writer.u32(*output_size);
            }
            Self::VideoAuthConfigure { channel, input } => {
                writer.u8(114);
                writer.u32(channel.raw());
                writer.count(input.len())?;
                writer.bytes(input);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        match tag {
            0 => Ok(Self::SetInputLayout(get_option_object(reader)?)),
            1 => {
                let start_slot = reader.u32()?;
                let slots = crate::codec::get_vec(reader, |reader| {
                    Ok(if reader.bool()? {
                        Some(VertexBufferSlot::decode(reader)?)
                    } else {
                        None
                    })
                })?;
                Ok(Self::SetVertexBuffers { start_slot, slots })
            }
            2 => Ok(Self::SetIndexBuffer {
                resource: get_option_object(reader)?,
                format: reader.u32()?,
                offset: reader.u32()?,
            }),
            3 => Ok(Self::SetPrimitiveTopology(reader.u32()?)),
            4 => Ok(Self::SetShader {
                stage: get_stage(reader)?,
                shader: get_option_object(reader)?,
                class_instances: get_object_vec(reader)?,
            }),
            5 => Ok(Self::SetConstantBuffers {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                buffers: get_object_vec(reader)?,
            }),
            6 => Ok(Self::SetConstantBufferRanges {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                buffers: get_object_vec(reader)?,
                first_constants: get_u32_vec(reader)?,
                num_constants: get_u32_vec(reader)?,
            }),
            7 => Ok(Self::SetShaderResources {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                views: get_object_vec(reader)?,
            }),
            8 => Ok(Self::SetSamplers {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                samplers: get_object_vec(reader)?,
            }),
            9 => Ok(Self::SetUnorderedAccessViews {
                start_slot: reader.u32()?,
                views: get_object_vec(reader)?,
                initial_counts: get_u32_vec(reader)?,
            }),
            10 => Ok(Self::SetRenderTargets {
                render_targets: get_object_vec(reader)?,
                depth_stencil: get_option_object(reader)?,
            }),
            11 => {
                let render_targets = if reader.bool()? {
                    Some(get_object_vec(reader)?)
                } else {
                    None
                };
                let depth_stencil = get_option_object(reader)?;
                let uav_start_slot = reader.u32()?;
                let uavs = if reader.bool()? {
                    Some(get_object_vec(reader)?)
                } else {
                    None
                };
                let initial_counts = get_u32_vec(reader)?;
                Ok(Self::SetRenderTargetsAndUnorderedAccessViews {
                    render_targets,
                    depth_stencil,
                    uav_start_slot,
                    uavs,
                    initial_counts,
                })
            }
            12 => Ok(Self::SetBlendState {
                state: get_option_object(reader)?,
                factor: get_f32_array(reader)?,
                sample_mask: reader.u32()?,
            }),
            13 => Ok(Self::SetDepthStencilState {
                state: get_option_object(reader)?,
                stencil_ref: reader.u32()?,
            }),
            14 => Ok(Self::SetRasterizerState(get_option_object(reader)?)),
            15 => Ok(Self::SetViewports(crate::codec::get_vec(
                reader,
                Viewport::decode,
            )?)),
            16 => Ok(Self::SetScissorRects(get_rects(reader)?)),
            17 => Ok(Self::ClearRenderTargetView {
                view: ObjectId::from_raw(reader.u32()?),
                color: get_f32_array(reader)?,
            }),
            18 => Ok(Self::ClearDepthStencilView {
                view: ObjectId::from_raw(reader.u32()?),
                flags: reader.u32()?,
                depth: reader.f32()?,
                stencil: reader.u8()?,
            }),
            19 => Ok(Self::ClearUnorderedAccessViewUint {
                view: ObjectId::from_raw(reader.u32()?),
                values: get_u32_array(reader)?,
            }),
            20 => Ok(Self::ClearUnorderedAccessViewFloat {
                view: ObjectId::from_raw(reader.u32()?),
                values: get_f32_array(reader)?,
            }),
            21 => Ok(Self::Draw {
                vertex_count: reader.u32()?,
                start_vertex: reader.u32()?,
            }),
            22 => Ok(Self::DrawIndexed {
                index_count: reader.u32()?,
                start_index: reader.u32()?,
                base_vertex: reader.i32()?,
            }),
            23 => Ok(Self::DrawInstanced {
                vertex_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_vertex: reader.u32()?,
                start_instance: reader.u32()?,
            }),
            24 => Ok(Self::DrawIndexedInstanced {
                index_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_index: reader.u32()?,
                base_vertex: reader.i32()?,
                start_instance: reader.u32()?,
            }),
            25 => Ok(Self::DrawAuto),
            26 => Ok(Self::DrawInstancedIndirect {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u32()?,
            }),
            27 => Ok(Self::DrawIndexedInstancedIndirect {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u32()?,
            }),
            28 => Ok(Self::Dispatch {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            }),
            29 => Ok(Self::DispatchIndirect {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u32()?,
            }),
            30 => Ok(Self::SetStreamOutputTargets {
                targets: crate::codec::get_vec(reader, |reader| {
                    Ok(if reader.bool()? {
                        Some(StreamOutputTarget::decode(reader)?)
                    } else {
                        None
                    })
                })?,
            }),
            31 => Ok(Self::BeginQuery(ObjectId::from_raw(reader.u32()?))),
            32 => Ok(Self::EndQuery(ObjectId::from_raw(reader.u32()?))),
            33 => Ok(Self::SetPredication {
                predicate: get_option_object(reader)?,
                value: reader.bool()?,
            }),
            34 => Ok(Self::CopyStructureCount {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
            }),
            35 => Ok(Self::CopyResource {
                destination: ObjectId::from_raw(reader.u32()?),
                source: ObjectId::from_raw(reader.u32()?),
            }),
            36 => Ok(Self::CopySubresourceRegion {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_x: reader.u32()?,
                destination_y: reader.u32()?,
                destination_z: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                source_box: get_box(reader)?,
            }),
            37 => Ok(Self::CopySubresourceRegion1 {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_x: reader.u32()?,
                destination_y: reader.u32()?,
                destination_z: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                source_box: get_box(reader)?,
                copy_flags: reader.u32()?,
            }),
            38 => Ok(Self::UpdateSubresource {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_box: get_box(reader)?,
                data: reader.bytes()?,
            }),
            39 => Ok(Self::UpdateSubresource1 {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_box: get_box(reader)?,
                copy_flags: reader.u32()?,
                data: reader.bytes()?,
            }),
            40 => Ok(Self::MapWrite {
                resource: ObjectId::from_raw(reader.u32()?),
                subresource: reader.u32()?,
                map_type: reader.u32()?,
                data: reader.bytes()?,
            }),
            41 => Ok(Self::ResolveSubresource {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                format: reader.u32()?,
            }),
            42 => Ok(Self::GenerateMips(ObjectId::from_raw(reader.u32()?))),
            43 => Ok(Self::ClearView {
                view: ObjectId::from_raw(reader.u32()?),
                color: get_f32_array(reader)?,
                rects: get_rects(reader)?,
            }),
            44 => Ok(Self::DiscardResource(ObjectId::from_raw(reader.u32()?))),
            45 => Ok(Self::DiscardView {
                view: ObjectId::from_raw(reader.u32()?),
                rects: get_rects(reader)?,
            }),
            46 => Ok(Self::SetResourceMinLOD {
                resource: ObjectId::from_raw(reader.u32()?),
                min_lod: reader.f32()?,
            }),
            47 => Ok(Self::ExecuteCommandList {
                list: ObjectId::from_raw(reader.u32()?),
                restore_state: reader.bool()?,
            }),
            48 => Ok(Self::ClearState),
            49 => Ok(Self::Flush),
            50 => Ok(Self::SwapDeviceContextState {
                state: ObjectId::from_raw(reader.u32()?),
                previous: get_option_object(reader)?,
            }),
            51 => Ok(Self::SignalFence {
                fence: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            }),
            52 => Ok(Self::WaitFence {
                fence: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            }),
            53 => Ok(Self::Flush1 {
                context_type: reader.u32()?,
            }),
            54 => Ok(Self::SetHardwareProtectionState {
                enabled: reader.bool()?,
            }),
            55 => Ok(Self::UpdateTileMappings {
                update: TileMappingUpdate::decode(reader)?,
            }),
            56 => Ok(Self::CopyTileMappings {
                copy: TileMappingCopy::decode(reader)?,
            }),
            57 => Ok(Self::CopyTiles {
                tiled_resource: ObjectId::from_raw(reader.u32()?),
                tile_region_start: TileCoordinate::decode(reader)?,
                tile_region_size: TileRegionSize::decode(reader)?,
                buffer: ObjectId::from_raw(reader.u32()?),
                buffer_start_offset: reader.u64()?,
                flags: reader.u32()?,
            }),
            58 => Ok(Self::UpdateTiles {
                destination: ObjectId::from_raw(reader.u32()?),
                tile_region_start: TileCoordinate::decode(reader)?,
                tile_region_size: TileRegionSize::decode(reader)?,
                data: reader.bytes()?,
                flags: reader.u32()?,
            }),
            59 => Ok(Self::ResizeTilePool {
                tile_pool: ObjectId::from_raw(reader.u32()?),
                new_size: reader.u64()?,
            }),
            60 => Ok(Self::TiledResourceBarrier {
                before: get_option_object(reader)?,
                after: get_option_object(reader)?,
            }),
            61 => Ok(Self::SetMarker {
                label: reader.string()?,
                data: reader.i32()?,
            }),
            62 => Ok(Self::BeginEvent {
                label: reader.string()?,
                data: reader.i32()?,
            }),
            63 => Ok(Self::EndEvent),
            64 => Ok(Self::WriteSubresource {
                resource: ObjectId::from_raw(reader.u32()?),
                subresource: reader.u32()?,
                destination_box: get_box(reader)?,
                data: reader.bytes()?,
            }),
            65 => Ok(Self::AcquireKeyedMutex {
                resource: ObjectId::from_raw(reader.u32()?),
                key: reader.u64()?,
                milliseconds: reader.u32()?,
            }),
            66 => Ok(Self::ReleaseKeyedMutex {
                resource: ObjectId::from_raw(reader.u32()?),
                key: reader.u64()?,
            }),
            67 => Ok(Self::VideoDecoderBeginFrame {
                decoder: ObjectId::from_raw(reader.u32()?),
                output_view: ObjectId::from_raw(reader.u32()?),
                content_key: reader.bytes()?,
            }),
            68 => Ok(Self::VideoDecoderGetBuffer {
                decoder: ObjectId::from_raw(reader.u32()?),
                buffer_type: reader.i32()?,
            }),
            69 => Ok(Self::VideoDecoderSubmitBuffers {
                decoder: ObjectId::from_raw(reader.u32()?),
                buffers: crate::codec::get_vec(reader, super::video::decode_buffer)?,
            }),
            70 => Ok(Self::VideoDecoderReleaseBuffer {
                decoder: ObjectId::from_raw(reader.u32()?),
                buffer_type: reader.i32()?,
            }),
            71 => Ok(Self::VideoDecoderEndFrame {
                decoder: ObjectId::from_raw(reader.u32()?),
            }),
            72 => Ok(Self::VideoProcessorSetOutputTargetRect {
                processor: ObjectId::from_raw(reader.u32()?),
                enable: reader.bool()?,
                rect: super::video::decode_rect(reader)?,
            }),
            73 => Ok(Self::VideoProcessorSetOutputBackgroundColor {
                processor: ObjectId::from_raw(reader.u32()?),
                ycbcr: reader.bool()?,
                color: super::video::decode_color(reader)?,
            }),
            74 => Ok(Self::VideoProcessorSetOutputColorSpace {
                processor: ObjectId::from_raw(reader.u32()?),
                color_space: reader.u32()?,
            }),
            75 => Ok(Self::VideoProcessorSetOutputAlphaFillMode {
                processor: ObjectId::from_raw(reader.u32()?),
                mode: reader.i32()?,
                stream_index: reader.u32()?,
            }),
            76 => Ok(Self::VideoProcessorSetOutputConstriction {
                processor: ObjectId::from_raw(reader.u32()?),
                enable: reader.bool()?,
                size: super::video::decode_size(reader)?,
            }),
            77 => Ok(Self::VideoProcessorSetOutputStereoMode {
                processor: ObjectId::from_raw(reader.u32()?),
                enable: reader.bool()?,
            }),
            78 => Ok(Self::VideoProcessorSetStreamFrameFormat {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                format: reader.i32()?,
            }),
            79 => Ok(Self::VideoProcessorSetStreamColorSpace {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                color_space: reader.u32()?,
            }),
            80 => Ok(Self::VideoProcessorSetStreamOutputRate {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                output_rate: reader.i32()?,
                repeat_frame: reader.bool()?,
                custom_rate: super::video::decode_optional_rational(reader)?,
            }),
            81 => Ok(Self::VideoProcessorSetStreamSourceRect {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                rect: super::video::decode_rect(reader)?,
            }),
            82 => Ok(Self::VideoProcessorSetStreamDestRect {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                rect: super::video::decode_rect(reader)?,
            }),
            83 => Ok(Self::VideoProcessorSetStreamAlpha {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                alpha: reader.f32()?,
            }),
            84 => Ok(Self::VideoProcessorSetStreamPalette {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                entries: get_u32_vec(reader)?,
            }),
            85 => Ok(Self::VideoProcessorSetStreamPixelAspectRatio {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                source_rate: super::video::decode_optional_rational(reader)?,
                destination_rate: super::video::decode_optional_rational(reader)?,
            }),
            86 => Ok(Self::VideoProcessorSetStreamLumaKey {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                lower: reader.f32()?,
                upper: reader.f32()?,
            }),
            87 => Ok(Self::VideoProcessorSetStreamStereoFormat {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                format: reader.i32()?,
                left_view_frame0: reader.bool()?,
                base_view_frame0: reader.bool()?,
                flip_mode: reader.i32()?,
                mono_offset: reader.i32()?,
            }),
            88 => Ok(Self::VideoProcessorSetStreamAutoProcessingMode {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
            }),
            89 => Ok(Self::VideoProcessorSetStreamFilter {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                filter: reader.i32()?,
                enable: reader.bool()?,
                level: reader.i32()?,
            }),
            90 => Ok(Self::VideoProcessorSetStreamRotation {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                rotation: reader.i32()?,
            }),
            91 => Ok(Self::VideoProcessorSetOutputColorSpace1 {
                processor: ObjectId::from_raw(reader.u32()?),
                color_space: reader.i32()?,
            }),
            92 => Ok(Self::VideoProcessorSetOutputShaderUsage {
                processor: ObjectId::from_raw(reader.u32()?),
                shader_usage: reader.bool()?,
            }),
            93 => Ok(Self::VideoProcessorSetStreamColorSpace1 {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                color_space: reader.i32()?,
            }),
            94 => Ok(Self::VideoProcessorSetStreamMirror {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                enable: reader.bool()?,
                flip_horizontal: reader.bool()?,
                flip_vertical: reader.bool()?,
            }),
            95 => Ok(Self::VideoProcessorBlt {
                processor: ObjectId::from_raw(reader.u32()?),
                output_view: ObjectId::from_raw(reader.u32()?),
                output_frame: reader.u32()?,
                streams: crate::codec::get_vec(reader, super::video::decode_stream)?,
            }),
            96 => Ok(Self::VideoDecoderBeginFrame1 {
                decoder: ObjectId::from_raw(reader.u32()?),
                output_view: ObjectId::from_raw(reader.u32()?),
                content_key: reader.bytes()?,
                histogram_offsets: get_u32_vec(reader)?,
                histogram_buffers: get_object_vec(reader)?,
            }),
            97 => Ok(Self::VideoDecoderSubmitBuffers1 {
                decoder: ObjectId::from_raw(reader.u32()?),
                buffers: crate::codec::get_vec(reader, super::video::decode_buffer1)?,
            }),
            98 => Ok(Self::VideoDecoderSubmitBuffers2 {
                decoder: ObjectId::from_raw(reader.u32()?),
                buffers: crate::codec::get_vec(reader, super::video::decode_buffer2)?,
            }),
            99 => Ok(Self::VideoDecoderExtension {
                decoder: ObjectId::from_raw(reader.u32()?),
                extension: super::video::decode_decoder_extension(reader)?,
            }),
            100 => Ok(Self::VideoDecoderEnableDownsampling {
                decoder: ObjectId::from_raw(reader.u32()?),
                input_color_space: reader.i32()?,
                output: super::video::decode_sample_desc(reader)?,
                reference_frame_count: reader.u32()?,
            }),
            101 => Ok(Self::VideoDecoderUpdateDownsampling {
                decoder: ObjectId::from_raw(reader.u32()?),
                output: super::video::decode_sample_desc(reader)?,
            }),
            102 => {
                let processor = ObjectId::from_raw(reader.u32()?);
                let guid_bytes = reader.slice(16)?.to_vec();
                let mut guid = [0u8; 16];
                guid.copy_from_slice(&guid_bytes);
                Ok(Self::VideoProcessorSetOutputExtension {
                    processor,
                    guid,
                    data: reader.bytes()?,
                })
            }
            103 => {
                let processor = ObjectId::from_raw(reader.u32()?);
                let stream = reader.u32()?;
                let guid_bytes = reader.slice(16)?.to_vec();
                let mut guid = [0u8; 16];
                guid.copy_from_slice(&guid_bytes);
                Ok(Self::VideoProcessorSetStreamExtension {
                    processor,
                    stream,
                    guid,
                    data: reader.bytes()?,
                })
            }
            104 => Ok(Self::VideoProcessorSetOutputHdrMetadata {
                processor: ObjectId::from_raw(reader.u32()?),
                metadata_type: reader.i32()?,
                data: reader.bytes()?,
            }),
            105 => Ok(Self::VideoProcessorSetStreamHdrMetadata {
                processor: ObjectId::from_raw(reader.u32()?),
                stream: reader.u32()?,
                metadata_type: reader.i32()?,
                data: reader.bytes()?,
            }),
            106 => Ok(Self::VideoCryptoNegotiateKeyExchange {
                session: ObjectId::from_raw(reader.u32()?),
                data: reader.bytes()?,
            }),
            107 => Ok(Self::VideoCryptoEncryptionBlt {
                session: ObjectId::from_raw(reader.u32()?),
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
                iv: reader.bytes()?,
            }),
            108 => Ok(Self::VideoCryptoDecryptionBlt {
                session: ObjectId::from_raw(reader.u32()?),
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
                encrypted_block_info: if reader.bool()? {
                    Some(super::video::decode_encrypted_block_info(reader)?)
                } else {
                    None
                },
                content_key: reader.bytes()?,
                iv: reader.bytes()?,
            }),
            109 => Ok(Self::VideoCryptoStartSessionKeyRefresh {
                session: ObjectId::from_raw(reader.u32()?),
                random_number_size: reader.u32()?,
            }),
            110 => Ok(Self::VideoCryptoFinishSessionKeyRefresh {
                session: ObjectId::from_raw(reader.u32()?),
            }),
            111 => Ok(Self::VideoCryptoGetEncryptionBltKey {
                session: ObjectId::from_raw(reader.u32()?),
                key_size: reader.u32()?,
            }),
            112 => Ok(Self::VideoAuthNegotiateKeyExchange {
                channel: ObjectId::from_raw(reader.u32()?),
                data: reader.bytes()?,
            }),
            113 => Ok(Self::VideoAuthQuery {
                channel: ObjectId::from_raw(reader.u32()?),
                input: reader.bytes()?,
                output_size: reader.u32()?,
            }),
            114 => Ok(Self::VideoAuthConfigure {
                channel: ObjectId::from_raw(reader.u32()?),
                input: reader.bytes()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d11 command",
                value: u32::from(value),
            }),
        }
    }
}

fn get_stage(reader: &mut Reader<'_>) -> Result<ShaderStage> {
    let code = reader.u8()?;
    ShaderStage::from_code(code).ok_or(Error::UnknownTag {
        kind: "direct3d11 shader stage",
        value: u32::from(code),
    })
}
