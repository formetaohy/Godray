use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::direct3d::{Box3D, Rect, Viewport};
use crate::error::{Error, Result};

use super::pipeline::ShaderStage;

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
    },
    SetConstantBuffers {
        stage: ShaderStage,
        start_slot: u32,
        buffers: Vec<Option<ObjectId>>,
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
        render_targets: Vec<Option<ObjectId>>,
        depth_stencil: Option<ObjectId>,
        uav_start_slot: u32,
        uavs: Vec<Option<ObjectId>>,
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
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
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
    UpdateSubresource {
        destination: ObjectId,
        destination_subresource: u32,
        destination_box: Option<Box3D>,
        data: Vec<u8>,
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
    ClearState,
    Flush,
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
            Self::SetShader { stage, shader } => {
                writer.u8(4);
                writer.u8(stage.code());
                put_option_object(writer, *shader);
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
            Self::SetShaderResources {
                stage,
                start_slot,
                views,
            } => {
                writer.u8(6);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, views);
            }
            Self::SetSamplers {
                stage,
                start_slot,
                samplers,
            } => {
                writer.u8(7);
                writer.u8(stage.code());
                writer.u32(*start_slot);
                put_object_vec(writer, samplers);
            }
            Self::SetUnorderedAccessViews {
                start_slot,
                views,
                initial_counts,
            } => {
                writer.u8(8);
                writer.u32(*start_slot);
                put_object_vec(writer, views);
                put_u32_vec(writer, initial_counts);
            }
            Self::SetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                writer.u8(9);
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
                writer.u8(10);
                put_object_vec(writer, render_targets);
                put_option_object(writer, *depth_stencil);
                writer.u32(*uav_start_slot);
                put_object_vec(writer, uavs);
                put_u32_vec(writer, initial_counts);
            }
            Self::SetBlendState {
                state,
                factor,
                sample_mask,
            } => {
                writer.u8(11);
                put_option_object(writer, *state);
                put_f32_array(writer, *factor);
                writer.u32(*sample_mask);
            }
            Self::SetDepthStencilState { state, stencil_ref } => {
                writer.u8(12);
                put_option_object(writer, *state);
                writer.u32(*stencil_ref);
            }
            Self::SetRasterizerState(state) => {
                writer.u8(13);
                put_option_object(writer, *state);
            }
            Self::SetViewports(viewports) => {
                writer.u8(14);
                crate::codec::put_vec(writer, viewports, |writer, viewport| {
                    viewport.encode(writer);
                    Ok(())
                })?;
            }
            Self::SetScissorRects(rects) => {
                writer.u8(15);
                crate::codec::put_vec(writer, rects, |writer, rect| {
                    rect.encode(writer);
                    Ok(())
                })?;
            }
            Self::ClearRenderTargetView { view, color } => {
                writer.u8(16);
                writer.u32(view.raw());
                put_f32_array(writer, *color);
            }
            Self::ClearDepthStencilView {
                view,
                flags,
                depth,
                stencil,
            } => {
                writer.u8(17);
                writer.u32(view.raw());
                writer.u32(*flags);
                writer.f32(*depth);
                writer.u8(*stencil);
            }
            Self::ClearUnorderedAccessViewUint { view, values } => {
                writer.u8(18);
                writer.u32(view.raw());
                put_u32_array(writer, *values);
            }
            Self::ClearUnorderedAccessViewFloat { view, values } => {
                writer.u8(19);
                writer.u32(view.raw());
                put_f32_array(writer, *values);
            }
            Self::Draw {
                vertex_count,
                start_vertex,
            } => {
                writer.u8(20);
                writer.u32(*vertex_count);
                writer.u32(*start_vertex);
            }
            Self::DrawIndexed {
                index_count,
                start_index,
                base_vertex,
            } => {
                writer.u8(21);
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
                writer.u8(22);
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
                writer.u8(23);
                writer.u32(*index_count_per_instance);
                writer.u32(*instance_count);
                writer.u32(*start_index);
                writer.i32(*base_vertex);
                writer.u32(*start_instance);
            }
            Self::Dispatch { x, y, z } => {
                writer.u8(24);
                writer.u32(*x);
                writer.u32(*y);
                writer.u32(*z);
            }
            Self::CopyResource {
                destination,
                source,
            } => {
                writer.u8(25);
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
                writer.u8(26);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(*destination_x);
                writer.u32(*destination_y);
                writer.u32(*destination_z);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                put_box(writer, *source_box);
            }
            Self::UpdateSubresource {
                destination,
                destination_subresource,
                destination_box,
                data,
            } => {
                writer.u8(27);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                put_box(writer, *destination_box);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::MapWrite {
                resource,
                subresource,
                map_type,
                data,
            } => {
                writer.u8(28);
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
                writer.u8(29);
                writer.u32(destination.raw());
                writer.u32(*destination_subresource);
                writer.u32(source.raw());
                writer.u32(*source_subresource);
                writer.u32(*format);
            }
            Self::GenerateMips(view) => {
                writer.u8(30);
                writer.u32(view.raw());
            }
            Self::ClearState => writer.u8(31),
            Self::Flush => writer.u8(32),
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
            }),
            5 => Ok(Self::SetConstantBuffers {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                buffers: get_object_vec(reader)?,
            }),
            6 => Ok(Self::SetShaderResources {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                views: get_object_vec(reader)?,
            }),
            7 => Ok(Self::SetSamplers {
                stage: get_stage(reader)?,
                start_slot: reader.u32()?,
                samplers: get_object_vec(reader)?,
            }),
            8 => Ok(Self::SetUnorderedAccessViews {
                start_slot: reader.u32()?,
                views: get_object_vec(reader)?,
                initial_counts: get_u32_vec(reader)?,
            }),
            9 => Ok(Self::SetRenderTargets {
                render_targets: get_object_vec(reader)?,
                depth_stencil: get_option_object(reader)?,
            }),
            10 => Ok(Self::SetRenderTargetsAndUnorderedAccessViews {
                render_targets: get_object_vec(reader)?,
                depth_stencil: get_option_object(reader)?,
                uav_start_slot: reader.u32()?,
                uavs: get_object_vec(reader)?,
                initial_counts: get_u32_vec(reader)?,
            }),
            11 => Ok(Self::SetBlendState {
                state: get_option_object(reader)?,
                factor: get_f32_array(reader)?,
                sample_mask: reader.u32()?,
            }),
            12 => Ok(Self::SetDepthStencilState {
                state: get_option_object(reader)?,
                stencil_ref: reader.u32()?,
            }),
            13 => Ok(Self::SetRasterizerState(get_option_object(reader)?)),
            14 => Ok(Self::SetViewports(crate::codec::get_vec(
                reader,
                Viewport::decode,
            )?)),
            15 => Ok(Self::SetScissorRects(crate::codec::get_vec(
                reader,
                Rect::decode,
            )?)),
            16 => Ok(Self::ClearRenderTargetView {
                view: ObjectId::from_raw(reader.u32()?),
                color: get_f32_array(reader)?,
            }),
            17 => Ok(Self::ClearDepthStencilView {
                view: ObjectId::from_raw(reader.u32()?),
                flags: reader.u32()?,
                depth: reader.f32()?,
                stencil: reader.u8()?,
            }),
            18 => Ok(Self::ClearUnorderedAccessViewUint {
                view: ObjectId::from_raw(reader.u32()?),
                values: get_u32_array(reader)?,
            }),
            19 => Ok(Self::ClearUnorderedAccessViewFloat {
                view: ObjectId::from_raw(reader.u32()?),
                values: get_f32_array(reader)?,
            }),
            20 => Ok(Self::Draw {
                vertex_count: reader.u32()?,
                start_vertex: reader.u32()?,
            }),
            21 => Ok(Self::DrawIndexed {
                index_count: reader.u32()?,
                start_index: reader.u32()?,
                base_vertex: reader.i32()?,
            }),
            22 => Ok(Self::DrawInstanced {
                vertex_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_vertex: reader.u32()?,
                start_instance: reader.u32()?,
            }),
            23 => Ok(Self::DrawIndexedInstanced {
                index_count_per_instance: reader.u32()?,
                instance_count: reader.u32()?,
                start_index: reader.u32()?,
                base_vertex: reader.i32()?,
                start_instance: reader.u32()?,
            }),
            24 => Ok(Self::Dispatch {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            }),
            25 => Ok(Self::CopyResource {
                destination: ObjectId::from_raw(reader.u32()?),
                source: ObjectId::from_raw(reader.u32()?),
            }),
            26 => Ok(Self::CopySubresourceRegion {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_x: reader.u32()?,
                destination_y: reader.u32()?,
                destination_z: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                source_box: get_box(reader)?,
            }),
            27 => Ok(Self::UpdateSubresource {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                destination_box: get_box(reader)?,
                data: reader.bytes()?,
            }),
            28 => Ok(Self::MapWrite {
                resource: ObjectId::from_raw(reader.u32()?),
                subresource: reader.u32()?,
                map_type: reader.u32()?,
                data: reader.bytes()?,
            }),
            29 => Ok(Self::ResolveSubresource {
                destination: ObjectId::from_raw(reader.u32()?),
                destination_subresource: reader.u32()?,
                source: ObjectId::from_raw(reader.u32()?),
                source_subresource: reader.u32()?,
                format: reader.u32()?,
            }),
            30 => Ok(Self::GenerateMips(ObjectId::from_raw(reader.u32()?))),
            31 => Ok(Self::ClearState),
            32 => Ok(Self::Flush),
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
