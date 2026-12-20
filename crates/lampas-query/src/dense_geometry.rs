use thiserror::Error;

const BLOCK_BYTES: usize = 128;
const BLOCK_BITS: usize = BLOCK_BYTES * 8;
const HEADER_BYTES: usize = 20;
const MAX_FRONT_BUFFER_BITS: usize = 96 * 8;
const MAX_REUSE_BUFFER_BITS: usize = 24 * 8;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("compressed triangle format {format} is not supported")]
    UnsupportedFormat { format: u32 },
    #[error("compressed triangle data size {size} is not a non-zero multiple of 128 bytes")]
    DataSize { size: u64 },
    #[error("dense geometry block {block} is invalid: {detail}")]
    Block { block: usize, detail: String },
    #[error("dense geometry declares {declared} triangle(s) but its blocks encode {decoded}")]
    TriangleCount { declared: u32, decoded: u64 },
    #[error("dense geometry declares {declared} vertices but its blocks encode {decoded}")]
    VertexCount { declared: u32, decoded: u64 },
}

#[derive(Debug, PartialEq)]
pub struct Decoded {
    pub triangles: Vec<[[f32; 3]; 3]>,
}

pub fn decode(
    data: &[u8],
    format: u32,
    declared_triangles: u32,
    declared_vertices: u32,
) -> Result<Decoded, Error> {
    if format != lampas_model::vulkan::acceleration::COMPRESSED_TRIANGLE_FORMAT_DGF1_AMDX {
        return Err(Error::UnsupportedFormat { format });
    }
    if !data.len().is_multiple_of(BLOCK_BYTES) {
        return Err(Error::DataSize {
            size: data.len() as u64,
        });
    }
    if data.is_empty() {
        if declared_triangles == 0 && declared_vertices == 0 {
            return Ok(Decoded {
                triangles: Vec::new(),
            });
        }
        return Err(Error::DataSize { size: 0 });
    }
    let mut triangles = Vec::with_capacity(declared_triangles as usize);
    let mut vertices = 0u64;
    for (block_index, block) in data.as_chunks::<BLOCK_BYTES>().0.iter().enumerate() {
        let decoded = decode_block(block, block_index)?;
        vertices += decoded.vertices as u64;
        triangles.extend(decoded.triangles);
    }
    if u64::from(declared_triangles) != triangles.len() as u64 {
        return Err(Error::TriangleCount {
            declared: declared_triangles,
            decoded: triangles.len() as u64,
        });
    }
    if u64::from(declared_vertices) != vertices {
        return Err(Error::VertexCount {
            declared: declared_vertices,
            decoded: vertices,
        });
    }
    Ok(Decoded { triangles })
}

struct DecodedBlock {
    vertices: usize,
    triangles: Vec<[[f32; 3]; 3]>,
}

fn invalid(block: usize, detail: impl Into<String>) -> Error {
    Error::Block {
        block,
        detail: detail.into(),
    }
}

fn word(block: &[u8], index: usize) -> u32 {
    let start = index * 4;
    u32::from_le_bytes([
        block[start],
        block[start + 1],
        block[start + 2],
        block[start + 3],
    ])
}

fn sign_extend_24(value: u32) -> i32 {
    ((value << 8) as i32) >> 8
}

fn read_bits(block: &[u8], start: usize, len: usize) -> u64 {
    if len == 0 {
        return 0;
    }
    let first = start / 8;
    let last = (start + len - 1) / 8;
    let mut value = 0u64;
    for (index, byte) in block[first..=last].iter().enumerate() {
        value |= u64::from(*byte) << (index * 8);
    }
    (value >> (start % 8)) & ((1u64 << len) - 1)
}

fn read_bit(block: &[u8], position: usize) -> bool {
    (block[position / 8] >> (position % 8)) & 1 != 0
}

fn round_up_8(bits: usize) -> usize {
    bits.div_ceil(8) * 8
}

fn bits_needed(max_value: usize) -> usize {
    if max_value == 0 {
        0
    } else {
        usize::BITS as usize - max_value.leading_zeros() as usize
    }
}

fn omm_palette_bits(descriptors: usize, num_triangles: usize) -> usize {
    if descriptors == 0 {
        return 0;
    }
    let hot_patch_dwords = 2 + descriptors;
    let index_bits = match descriptors {
        1 => 0,
        2 => 1,
        3 | 4 => 2,
        _ => 3,
    };
    32 * hot_patch_dwords + round_up_8(index_bits * num_triangles)
}

fn geom_palette_bits(meta: u32, num_triangles: usize, block: usize) -> Result<usize, Error> {
    let prefix_bits = (meta & 0x1f) as usize;
    if prefix_bits > 25 {
        return Err(invalid(
            block,
            format!("geomID palette prefix width {prefix_bits} exceeds 25 bits"),
        ));
    }
    let count = ((meta >> 5) & 0x1f) as usize + 1;
    let payload_bits = 25 - prefix_bits;
    let index_bits = bits_needed(count - 1);
    Ok(round_up_8(
        prefix_bits + num_triangles * index_bits + count * payload_bits,
    ))
}

fn decode_block(block: &[u8], block_index: usize) -> Result<DecodedBlock, Error> {
    let w0 = word(block, 0);
    if w0 & 0xff != 0x6 {
        return Err(invalid(
            block_index,
            format!("header magic 0x{:x} is not 0x6", w0 & 0xff),
        ));
    }
    let bits_per_index = ((w0 >> 8) & 0x3) as usize + 3;
    let num_vertices = ((w0 >> 10) & 0x3f) as usize + 1;
    let num_triangles = ((w0 >> 16) & 0x3f) as usize + 1;
    let geom_id_meta = (w0 >> 22) & 0x3ff;

    let w1 = word(block, 1);
    let exponent = (w1 & 0xff) as u8;
    if !(1..=232).contains(&exponent) {
        return Err(invalid(
            block_index,
            format!("exponent {exponent} is outside the supported range 1..=232"),
        ));
    }
    let x_anchor = sign_extend_24((w1 >> 8) & 0x00ff_ffff);

    let w2 = word(block, 2);
    let x_bits = ((w2 & 0xf) + 1) as usize;
    let y_bits = (((w2 >> 4) & 0xf) + 1) as usize;
    let y_anchor = sign_extend_24((w2 >> 8) & 0x00ff_ffff);

    let w3 = word(block, 3);
    let z_bits = ((w3 & 0xf) + 1) as usize;
    let omm_descriptors = ((w3 >> 4) & 0x7) as usize;
    let geom_id_mode = (w3 >> 7) & 1;
    let z_anchor = sign_extend_24((w3 >> 8) & 0x00ff_ffff);

    let w4 = word(block, 4);
    let have_user_data = (w4 >> 29) & 1 != 0;
    if (w4 >> 30) & 0x3 != 0 {
        return Err(invalid(
            block_index,
            "header reserved bits are not zero".to_owned(),
        ));
    }
    let vertex_element_bits = x_bits + y_bits + z_bits;
    if !vertex_element_bits.is_multiple_of(4) {
        return Err(invalid(
            block_index,
            format!("vertex bit width {vertex_element_bits} is not a multiple of 4"),
        ));
    }

    let user_data_bits = if have_user_data { 32 } else { 0 };
    let vertex_section_bits = round_up_8(num_vertices * vertex_element_bits);
    let omm_bits = omm_palette_bits(omm_descriptors, num_triangles);
    let geom_bits = if geom_id_mode == 0 {
        0
    } else {
        geom_palette_bits(geom_id_meta, num_triangles, block_index)?
    };
    let front_bits = vertex_section_bits + omm_bits + geom_bits;
    if front_bits > MAX_FRONT_BUFFER_BITS {
        return Err(invalid(
            block_index,
            format!("front buffer is {front_bits} bits, exceeding 96 bytes"),
        ));
    }
    let header_bits = HEADER_BYTES * 8;
    let vertex_start = header_bits + user_data_bits;
    let vertex_pad_bits = vertex_section_bits - num_vertices * vertex_element_bits;
    if vertex_pad_bits > 0
        && read_bits(
            block,
            vertex_start + num_vertices * vertex_element_bits,
            vertex_pad_bits,
        ) != 0
    {
        return Err(invalid(
            block_index,
            "vertex data padding bits are not zero".to_owned(),
        ));
    }
    let omm_start = vertex_start + vertex_section_bits;
    if omm_descriptors != 0 {
        let hot_patch_bits = 32 * (2 + omm_descriptors);
        let index_bits = match omm_descriptors {
            1 => 0,
            2 => 1,
            3 | 4 => 2,
            _ => 3,
        };
        let payload_bits = index_bits * num_triangles;
        let pad_bits = round_up_8(payload_bits) - payload_bits;
        if pad_bits > 0
            && read_bits(block, omm_start + hot_patch_bits + payload_bits, pad_bits) != 0
        {
            return Err(invalid(
                block_index,
                "opacity micromap palette padding bits are not zero".to_owned(),
            ));
        }
    }
    let geom_start = omm_start + omm_bits;
    if geom_id_mode != 0 {
        let prefix_bits = (geom_id_meta & 0x1f) as usize;
        let count = ((geom_id_meta >> 5) & 0x1f) as usize + 1;
        let raw_bits =
            prefix_bits + num_triangles * bits_needed(count - 1) + count * (25 - prefix_bits);
        let pad_bits = round_up_8(raw_bits) - raw_bits;
        if pad_bits > 0 && read_bits(block, geom_start + raw_bits, pad_bits) != 0 {
            return Err(invalid(
                block_index,
                "geomID palette padding bits are not zero".to_owned(),
            ));
        }
    }
    let reuse_start = geom_start + geom_bits;

    let control_bits = 2 * (num_triangles - 1);
    let is_first_end = BLOCK_BITS - control_bits;
    let mut controls = Vec::with_capacity(num_triangles);
    controls.push(0u8);
    for index in 1..num_triangles {
        controls.push(read_bits(block, BLOCK_BITS - 2 * index, 2) as u8);
    }
    let stored_indices: usize = controls[1..]
        .iter()
        .map(|control| if *control == 0 { 3 } else { 1 })
        .sum();
    let is_first_start = is_first_end - stored_indices;
    if reuse_start > is_first_start {
        return Err(invalid(
            block_index,
            "front buffer and index buffer overlap".to_owned(),
        ));
    }
    let non_first = (0..stored_indices)
        .filter(|position| !read_bit(block, is_first_end - 1 - position))
        .count();
    let reuse_bits = non_first * bits_per_index;
    let reuse_end = reuse_start + reuse_bits;
    if reuse_bits > MAX_REUSE_BUFFER_BITS || reuse_end > is_first_start {
        return Err(invalid(
            block_index,
            "reused index buffer exceeds its budget or overlaps the is-first bits".to_owned(),
        ));
    }

    let mut indices = Vec::with_capacity(3 + stored_indices);
    indices.extend_from_slice(&[0u8, 1, 2]);
    let mut vertex_counter = 3usize;
    let mut reuse_position = reuse_start;
    for position in 0..stored_indices {
        let is_first = read_bit(block, is_first_end - 1 - position);
        let value = if is_first {
            let value = vertex_counter;
            vertex_counter += 1;
            value
        } else {
            let value = read_bits(block, reuse_position, bits_per_index) as usize;
            reuse_position += bits_per_index;
            if value >= vertex_counter {
                return Err(invalid(
                    block_index,
                    format!("reused vertex index {value} has not been introduced yet"),
                ));
            }
            value
        };
        if value >= num_vertices {
            return Err(invalid(
                block_index,
                format!("vertex index {value} exceeds the declared {num_vertices} vertices"),
            ));
        }
        indices.push(value as u8);
    }
    if vertex_counter > num_vertices {
        return Err(invalid(
            block_index,
            format!(
                "topology introduces {vertex_counter} vertices but the block declares {num_vertices}"
            ),
        ));
    }

    let scale = f32::from_bits(u32::from(exponent) << 23);
    let mask_x = (1u64 << x_bits) - 1;
    let mask_y = (1u64 << y_bits) - 1;
    let mask_z = (1u64 << z_bits) - 1;
    let mut vertices = Vec::with_capacity(num_vertices);
    for vertex in 0..num_vertices {
        let raw = read_bits(
            block,
            vertex_start + vertex * vertex_element_bits,
            vertex_element_bits,
        );
        let ox = (raw & mask_x) as i32;
        let oy = ((raw >> x_bits) & mask_y) as i32;
        let oz = ((raw >> (x_bits + y_bits)) & mask_z) as i32;
        vertices.push([
            (x_anchor + ox) as f32 * scale,
            (y_anchor + oy) as f32 * scale,
            (z_anchor + oz) as f32 * scale,
        ]);
    }

    let mut triangles = Vec::with_capacity(num_triangles);
    let mut previous = [0usize; 3];
    let mut previous_previous = [0usize; 3];
    let mut previous_control = 0u8;
    let mut index_position = 0usize;
    for (triangle_index, control) in controls.iter().copied().enumerate() {
        let positions = match control {
            0 => {
                let positions = [index_position, index_position + 1, index_position + 2];
                index_position += 3;
                positions
            }
            1 => {
                let positions = [previous[2], previous[1], index_position];
                index_position += 1;
                positions
            }
            2 => {
                let positions = [previous[0], previous[2], index_position];
                index_position += 1;
                positions
            }
            3 => {
                if triangle_index < 2 {
                    return Err(invalid(
                        block_index,
                        "backtrack control has no two predecessor triangles".to_owned(),
                    ));
                }
                let reused = match previous_control {
                    1 => [previous_previous[0], previous_previous[2]],
                    2 => [previous_previous[2], previous_previous[1]],
                    _ => {
                        return Err(invalid(
                            block_index,
                            "backtrack control follows a triangle that did not reuse an edge"
                                .to_owned(),
                        ));
                    }
                };
                let positions = [reused[0], reused[1], index_position];
                index_position += 1;
                positions
            }
            other => {
                return Err(invalid(
                    block_index,
                    format!("triangle control {other} is invalid"),
                ));
            }
        };
        if positions.iter().any(|position| *position >= indices.len()) {
            return Err(invalid(
                block_index,
                "triangle topology references an index outside the block".to_owned(),
            ));
        }
        triangles.push([
            vertices[indices[positions[0]] as usize],
            vertices[indices[positions[1]] as usize],
            vertices[indices[positions[2]] as usize],
        ]);
        previous_previous = previous;
        previous = positions;
        previous_control = control;
    }
    debug_assert_eq!(indices.len(), index_position);
    Ok(DecodedBlock {
        vertices: num_vertices,
        triangles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(hex: &str) -> Vec<u8> {
        hex.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn decodes_reference_dgf1_blocks_with_backtrack_palette_omm_and_user_data() {
        let first = block(concat!(
            "0610c20e7ffeffff33ffffff030000006400000000a000a05005820100000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "000000000000000000000000000000000000000000000000000000000000007c"
        ));
        let second = block(concat!(
            "060840068000000073000000a30000000a00002044332211810c10f000100000",
            "000000000000000000000000000001d007000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000"
        ));
        assert_eq!(first.len(), BLOCK_BYTES);
        assert_eq!(second.len(), BLOCK_BYTES);
        let mut data = first;
        data.extend_from_slice(&second);
        let decoded = decode(&data, 0, 4, 8).unwrap();
        assert_eq!(decoded.triangles.len(), 4);
        assert_eq!(
            decoded.triangles[0],
            [[-2.0, -1.0, 0.0], [8.0, -1.0, 0.0], [-2.0, 9.0, 0.0]]
        );
        assert_eq!(
            decoded.triangles[1],
            [[-2.0, 9.0, 0.0], [8.0, -1.0, 0.0], [3.0, 4.0, 0.0]]
        );
        assert_eq!(
            decoded.triangles[2],
            [[-2.0, -1.0, 0.0], [-2.0, 9.0, 0.0], [0.0, 7.0, 1.0]]
        );
        assert_eq!(
            decoded.triangles[3],
            [[2.0, 400.0, 0.0], [0.0, 2.0, 30.0], [0.0, 0.0, 2.0]]
        );
        assert_eq!(
            decode(&data, 1, 4, 8),
            Err(Error::UnsupportedFormat { format: 1 })
        );
        assert_eq!(
            decode(&data, 0, 3, 8),
            Err(Error::TriangleCount {
                declared: 3,
                decoded: 4
            })
        );
    }
}
