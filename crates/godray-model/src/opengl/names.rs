use godray_image::PixelFormat;

use super::gl;
use super::resource::{ShaderStage, TextureTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadPlane {
    pub aspect: godray_image::ImageAspect,
    pub format: u32,
    pub kind: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadFormat {
    pub pixel_format: PixelFormat,
    pub compressed: bool,
    pub planes: &'static [UploadPlane],
}

const COLOR_PLANE: &[UploadPlane] = &[UploadPlane {
    aspect: godray_image::ImageAspect::Color,
    format: 0,
    kind: 0,
}];
const DEPTH_PLANE: &[UploadPlane] = &[UploadPlane {
    aspect: godray_image::ImageAspect::Depth,
    format: 0,
    kind: 0,
}];
const DEPTH24_STENCIL_PLANES: &[UploadPlane] = &[
    UploadPlane {
        aspect: godray_image::ImageAspect::Depth,
        format: gl::DEPTH_COMPONENT,
        kind: gl::UNSIGNED_INT,
    },
    UploadPlane {
        aspect: godray_image::ImageAspect::Stencil,
        format: gl::STENCIL_INDEX,
        kind: gl::UNSIGNED_BYTE,
    },
];
const DEPTH32F_STENCIL_PLANES: &[UploadPlane] = &[
    UploadPlane {
        aspect: godray_image::ImageAspect::Depth,
        format: gl::DEPTH_COMPONENT,
        kind: gl::FLOAT,
    },
    UploadPlane {
        aspect: godray_image::ImageAspect::Stencil,
        format: gl::STENCIL_INDEX,
        kind: gl::UNSIGNED_BYTE,
    },
];

pub struct FormatInfo {
    pub internal_format: u32,
    pub pixel_format: PixelFormat,
    pub compressed: bool,
    pub planes: &'static [UploadPlane],
    pub format: u32,
    pub kind: u32,
}

const fn color(
    internal_format: u32,
    pixel_format: PixelFormat,
    format: u32,
    kind: u32,
) -> FormatInfo {
    FormatInfo {
        internal_format,
        pixel_format,
        compressed: false,
        planes: COLOR_PLANE,
        format,
        kind,
    }
}

const fn depth(internal_format: u32, pixel_format: PixelFormat) -> FormatInfo {
    FormatInfo {
        internal_format,
        pixel_format,
        compressed: false,
        planes: DEPTH_PLANE,
        format: gl::DEPTH_COMPONENT,
        kind: gl::FLOAT,
    }
}

const fn depth_stencil(
    internal_format: u32,
    pixel_format: PixelFormat,
    kind: u32,
    planes: &'static [UploadPlane],
) -> FormatInfo {
    FormatInfo {
        internal_format,
        pixel_format,
        compressed: false,
        planes,
        format: gl::DEPTH_STENCIL,
        kind,
    }
}

const fn compressed(internal_format: u32, pixel_format: PixelFormat) -> FormatInfo {
    FormatInfo {
        internal_format,
        pixel_format,
        compressed: true,
        planes: COLOR_PLANE,
        format: 0,
        kind: 0,
    }
}

const FORMATS: &[FormatInfo] = &[
    color(gl::RED, PixelFormat::R8Unorm, gl::RED, gl::UNSIGNED_BYTE),
    color(gl::RG, PixelFormat::R8G8Unorm, gl::RG, gl::UNSIGNED_BYTE),
    color(
        gl::RGB,
        PixelFormat::R8G8B8Unorm,
        gl::RGB,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::RGBA,
        PixelFormat::R8G8B8A8Unorm,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
    ),
    color(gl::R8, PixelFormat::R8Unorm, gl::RED, gl::UNSIGNED_BYTE),
    color(gl::R8_SNORM, PixelFormat::R8Snorm, gl::RED, gl::BYTE),
    color(gl::R8I, PixelFormat::R8Sint, gl::RED_INTEGER, gl::BYTE),
    color(
        gl::R8UI,
        PixelFormat::R8Uint,
        gl::RED_INTEGER,
        gl::UNSIGNED_BYTE,
    ),
    color(gl::RG8, PixelFormat::R8G8Unorm, gl::RG, gl::UNSIGNED_BYTE),
    color(gl::RG8_SNORM, PixelFormat::R8G8Snorm, gl::RG, gl::BYTE),
    color(gl::RG8I, PixelFormat::R8G8Sint, gl::RG_INTEGER, gl::BYTE),
    color(
        gl::RG8UI,
        PixelFormat::R8G8Uint,
        gl::RG_INTEGER,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::RGB8,
        PixelFormat::R8G8B8Unorm,
        gl::RGB,
        gl::UNSIGNED_BYTE,
    ),
    color(gl::RGB8_SNORM, PixelFormat::R8G8B8Snorm, gl::RGB, gl::BYTE),
    color(
        gl::RGB8I,
        PixelFormat::R8G8B8Sint,
        gl::RGB_INTEGER,
        gl::BYTE,
    ),
    color(
        gl::RGB8UI,
        PixelFormat::R8G8B8Uint,
        gl::RGB_INTEGER,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::RGBA8,
        PixelFormat::R8G8B8A8Unorm,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::RGBA8_SNORM,
        PixelFormat::R8G8B8A8Snorm,
        gl::RGBA,
        gl::BYTE,
    ),
    color(
        gl::RGBA8I,
        PixelFormat::R8G8B8A8Sint,
        gl::RGBA_INTEGER,
        gl::BYTE,
    ),
    color(
        gl::RGBA8UI,
        PixelFormat::R8G8B8A8Uint,
        gl::RGBA_INTEGER,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::SRGB8,
        PixelFormat::R8G8B8Srgb,
        gl::RGB,
        gl::UNSIGNED_BYTE,
    ),
    color(
        gl::SRGB8_ALPHA8,
        PixelFormat::R8G8B8A8Srgb,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
    ),
    color(gl::R16, PixelFormat::R16Unorm, gl::RED, gl::UNSIGNED_SHORT),
    color(
        gl::RG16,
        PixelFormat::R16G16Unorm,
        gl::RG,
        gl::UNSIGNED_SHORT,
    ),
    color(
        gl::RGB16,
        PixelFormat::R16G16B16Unorm,
        gl::RGB,
        gl::UNSIGNED_SHORT,
    ),
    color(
        gl::RGBA16,
        PixelFormat::R16G16B16A16Unorm,
        gl::RGBA,
        gl::UNSIGNED_SHORT,
    ),
    color(gl::R16F, PixelFormat::R16Sfloat, gl::RED, gl::HALF_FLOAT),
    color(gl::RG16F, PixelFormat::R16G16Sfloat, gl::RG, gl::HALF_FLOAT),
    color(
        gl::RGB16F,
        PixelFormat::R16G16B16Sfloat,
        gl::RGB,
        gl::HALF_FLOAT,
    ),
    color(
        gl::RGBA16F,
        PixelFormat::R16G16B16A16Sfloat,
        gl::RGBA,
        gl::HALF_FLOAT,
    ),
    color(gl::R32F, PixelFormat::R32Sfloat, gl::RED, gl::FLOAT),
    color(gl::RG32F, PixelFormat::R32G32Sfloat, gl::RG, gl::FLOAT),
    color(gl::RGB32F, PixelFormat::R32G32B32Sfloat, gl::RGB, gl::FLOAT),
    color(
        gl::RGBA32F,
        PixelFormat::R32G32B32A32Sfloat,
        gl::RGBA,
        gl::FLOAT,
    ),
    color(gl::R16I, PixelFormat::R16Sint, gl::RED_INTEGER, gl::SHORT),
    color(
        gl::R16UI,
        PixelFormat::R16Uint,
        gl::RED_INTEGER,
        gl::UNSIGNED_SHORT,
    ),
    color(
        gl::RG16I,
        PixelFormat::R16G16Sint,
        gl::RG_INTEGER,
        gl::SHORT,
    ),
    color(
        gl::RG16UI,
        PixelFormat::R16G16Uint,
        gl::RG_INTEGER,
        gl::UNSIGNED_SHORT,
    ),
    color(
        gl::RGBA16I,
        PixelFormat::R16G16B16A16Sint,
        gl::RGBA_INTEGER,
        gl::SHORT,
    ),
    color(
        gl::RGBA16UI,
        PixelFormat::R16G16B16A16Uint,
        gl::RGBA_INTEGER,
        gl::UNSIGNED_SHORT,
    ),
    color(gl::R32I, PixelFormat::R32Sint, gl::RED_INTEGER, gl::INT),
    color(
        gl::R32UI,
        PixelFormat::R32Uint,
        gl::RED_INTEGER,
        gl::UNSIGNED_INT,
    ),
    color(gl::RG32I, PixelFormat::R32G32Sint, gl::RG_INTEGER, gl::INT),
    color(
        gl::RG32UI,
        PixelFormat::R32G32Uint,
        gl::RG_INTEGER,
        gl::UNSIGNED_INT,
    ),
    color(
        gl::RGBA32I,
        PixelFormat::R32G32B32A32Sint,
        gl::RGBA_INTEGER,
        gl::INT,
    ),
    color(
        gl::RGBA32UI,
        PixelFormat::R32G32B32A32Uint,
        gl::RGBA_INTEGER,
        gl::UNSIGNED_INT,
    ),
    color(
        gl::R11F_G11F_B10F,
        PixelFormat::B10G11R11UfloatPack32,
        gl::RGB,
        gl::UNSIGNED_INT_10F_11F_11F_REV,
    ),
    color(
        gl::RGB9_E5,
        PixelFormat::E5B9G9R9UfloatPack32,
        gl::RGB,
        gl::UNSIGNED_INT_5_9_9_9_REV,
    ),
    color(
        gl::RGB10_A2,
        PixelFormat::A2B10G10R10UnormPack32,
        gl::RGBA,
        gl::UNSIGNED_INT_2_10_10_10_REV,
    ),
    color(
        gl::RGB10_A2UI,
        PixelFormat::A2B10G10R10UintPack32,
        gl::RGBA_INTEGER,
        gl::UNSIGNED_INT_2_10_10_10_REV,
    ),
    color(
        gl::RGB565,
        PixelFormat::R5G6B5UnormPack16,
        gl::RGB,
        gl::UNSIGNED_SHORT_5_6_5,
    ),
    color(
        gl::RGBA4,
        PixelFormat::R4G4B4A4UnormPack16,
        gl::RGBA,
        gl::UNSIGNED_SHORT_4_4_4_4,
    ),
    color(
        gl::RGB5_A1,
        PixelFormat::R5G5B5A1UnormPack16,
        gl::RGBA,
        gl::UNSIGNED_SHORT_5_5_5_1,
    ),
    depth(gl::DEPTH_COMPONENT, PixelFormat::D32Sfloat),
    depth(gl::DEPTH_COMPONENT16, PixelFormat::D32Sfloat),
    depth(gl::DEPTH_COMPONENT24, PixelFormat::D32Sfloat),
    depth(gl::DEPTH_COMPONENT32, PixelFormat::D32Sfloat),
    depth(gl::DEPTH_COMPONENT32F, PixelFormat::D32Sfloat),
    FormatInfo {
        internal_format: gl::STENCIL_INDEX,
        pixel_format: PixelFormat::S8Uint,
        compressed: false,
        planes: &[UploadPlane {
            aspect: godray_image::ImageAspect::Stencil,
            format: gl::STENCIL_INDEX,
            kind: gl::UNSIGNED_BYTE,
        }],
        format: gl::STENCIL_INDEX,
        kind: gl::UNSIGNED_BYTE,
    },
    FormatInfo {
        internal_format: gl::STENCIL_INDEX8,
        pixel_format: PixelFormat::S8Uint,
        compressed: false,
        planes: &[UploadPlane {
            aspect: godray_image::ImageAspect::Stencil,
            format: gl::STENCIL_INDEX,
            kind: gl::UNSIGNED_BYTE,
        }],
        format: gl::STENCIL_INDEX,
        kind: gl::UNSIGNED_BYTE,
    },
    depth_stencil(
        gl::DEPTH_STENCIL,
        PixelFormat::D24UnormS8Uint,
        gl::UNSIGNED_INT_24_8,
        DEPTH24_STENCIL_PLANES,
    ),
    depth_stencil(
        gl::DEPTH24_STENCIL8,
        PixelFormat::D24UnormS8Uint,
        gl::UNSIGNED_INT_24_8,
        DEPTH24_STENCIL_PLANES,
    ),
    depth_stencil(
        gl::DEPTH32F_STENCIL8,
        PixelFormat::D32SfloatS8Uint,
        gl::FLOAT_32_UNSIGNED_INT_24_8_REV,
        DEPTH32F_STENCIL_PLANES,
    ),
    compressed(gl::COMPRESSED_RED, PixelFormat::BC4UnormBlock),
    compressed(gl::COMPRESSED_RG, PixelFormat::BC5UnormBlock),
    compressed(
        gl::COMPRESSED_RGB_S3TC_DXT1_EXT,
        PixelFormat::BC1RgbUnormBlock,
    ),
    compressed(
        gl::COMPRESSED_RGBA_S3TC_DXT1_EXT,
        PixelFormat::BC1RgbaUnormBlock,
    ),
    compressed(
        gl::COMPRESSED_RGBA_S3TC_DXT3_EXT,
        PixelFormat::BC2UnormBlock,
    ),
    compressed(
        gl::COMPRESSED_RGBA_S3TC_DXT5_EXT,
        PixelFormat::BC3UnormBlock,
    ),
    compressed(gl::COMPRESSED_RED_RGTC1, PixelFormat::BC4UnormBlock),
    compressed(gl::COMPRESSED_SIGNED_RED_RGTC1, PixelFormat::BC4SnormBlock),
    compressed(gl::COMPRESSED_RG_RGTC2, PixelFormat::BC5UnormBlock),
    compressed(gl::COMPRESSED_SIGNED_RG_RGTC2, PixelFormat::BC5SnormBlock),
    compressed(gl::COMPRESSED_RGB8_ETC2, PixelFormat::ETC2R8G8B8UnormBlock),
    compressed(gl::COMPRESSED_SRGB8_ETC2, PixelFormat::ETC2R8G8B8SrgbBlock),
    compressed(
        gl::COMPRESSED_RGB8_PUNCHTHROUGH_ALPHA1_ETC2,
        PixelFormat::ETC2R8G8B8A1UnormBlock,
    ),
    compressed(
        gl::COMPRESSED_SRGB8_PUNCHTHROUGH_ALPHA1_ETC2,
        PixelFormat::ETC2R8G8B8A1SrgbBlock,
    ),
    compressed(
        gl::COMPRESSED_RGBA8_ETC2_EAC,
        PixelFormat::ETC2R8G8B8A8UnormBlock,
    ),
    compressed(
        gl::COMPRESSED_SRGB8_ALPHA8_ETC2_EAC,
        PixelFormat::ETC2R8G8B8A8SrgbBlock,
    ),
    compressed(gl::COMPRESSED_RGBA_BPTC_UNORM, PixelFormat::BC7UnormBlock),
    compressed(
        gl::COMPRESSED_SRGB_ALPHA_BPTC_UNORM,
        PixelFormat::BC7SrgbBlock,
    ),
    compressed(
        gl::COMPRESSED_RGB_BPTC_SIGNED_FLOAT,
        PixelFormat::BC6HSfloatBlock,
    ),
    compressed(
        gl::COMPRESSED_RGB_BPTC_UNSIGNED_FLOAT,
        PixelFormat::BC6HUfloatBlock,
    ),
];

pub fn format_info(internal_format: u32) -> Option<&'static FormatInfo> {
    FORMATS
        .iter()
        .find(|info| info.internal_format == internal_format)
}

pub fn storage_internal_format(internal_format: u32) -> u32 {
    match internal_format {
        gl::RED => gl::R8,
        gl::RG => gl::RG8,
        gl::RGB => gl::RGB8,
        gl::RGBA => gl::RGBA8,
        gl::DEPTH_COMPONENT => gl::DEPTH_COMPONENT24,
        gl::STENCIL_INDEX => gl::STENCIL_INDEX8,
        gl::DEPTH_STENCIL => gl::DEPTH24_STENCIL8,
        other => other,
    }
}

pub fn gl_texture_target_name(target: TextureTarget) -> &'static str {
    match target {
        TextureTarget::Texture1D => "1d",
        TextureTarget::Texture2D => "2d",
        TextureTarget::Texture3D => "3d",
        TextureTarget::TextureRectangle => "rectangle",
        TextureTarget::TextureCubeMap => "cube-map",
        TextureTarget::Texture1DArray => "1d-array",
        TextureTarget::Texture2DArray => "2d-array",
        TextureTarget::TextureCubeMapArray => "cube-map-array",
        TextureTarget::Texture2DMultisample => "2d-multisample",
        TextureTarget::Texture2DMultisampleArray => "2d-multisample-array",
        TextureTarget::TextureBuffer => "buffer",
    }
}

pub fn texture_target(target: u32) -> Option<TextureTarget> {
    Some(match target {
        gl::TEXTURE_1D => TextureTarget::Texture1D,
        gl::TEXTURE_2D => TextureTarget::Texture2D,
        gl::TEXTURE_3D => TextureTarget::Texture3D,
        gl::TEXTURE_RECTANGLE => TextureTarget::TextureRectangle,
        gl::TEXTURE_CUBE_MAP => TextureTarget::TextureCubeMap,
        gl::TEXTURE_1D_ARRAY => TextureTarget::Texture1DArray,
        gl::TEXTURE_2D_ARRAY => TextureTarget::Texture2DArray,
        gl::TEXTURE_CUBE_MAP_ARRAY => TextureTarget::TextureCubeMapArray,
        gl::TEXTURE_2D_MULTISAMPLE => TextureTarget::Texture2DMultisample,
        gl::TEXTURE_2D_MULTISAMPLE_ARRAY => TextureTarget::Texture2DMultisampleArray,
        gl::TEXTURE_BUFFER => TextureTarget::TextureBuffer,
        _ => return None,
    })
}

pub fn shader_stage(stage: u32) -> Option<ShaderStage> {
    Some(match stage {
        gl::VERTEX_SHADER => ShaderStage::Vertex,
        gl::TESS_CONTROL_SHADER => ShaderStage::TessControl,
        gl::TESS_EVALUATION_SHADER => ShaderStage::TessEvaluation,
        gl::GEOMETRY_SHADER => ShaderStage::Geometry,
        gl::FRAGMENT_SHADER => ShaderStage::Fragment,
        gl::COMPUTE_SHADER => ShaderStage::Compute,
        _ => return None,
    })
}

pub fn cap_name(cap: u32) -> Option<&'static str> {
    Some(match cap {
        gl::DEPTH_TEST => "depth-test",
        gl::BLEND => "blend",
        gl::CULL_FACE => "cull-face",
        gl::SCISSOR_TEST => "scissor-test",
        gl::STENCIL_TEST => "stencil-test",
        gl::DITHER => "dither",
        gl::POLYGON_OFFSET_FILL => "polygon-offset-fill",
        gl::POLYGON_OFFSET_LINE => "polygon-offset-line",
        gl::POLYGON_OFFSET_POINT => "polygon-offset-point",
        gl::RASTERIZER_DISCARD => "rasterizer-discard",
        gl::PRIMITIVE_RESTART => "primitive-restart",
        gl::PRIMITIVE_RESTART_FIXED_INDEX => "primitive-restart-fixed-index",
        gl::COLOR_LOGIC_OP => "color-logic-op",
        gl::FRAMEBUFFER_SRGB => "framebuffer-srgb",
        gl::MULTISAMPLE => "multisample",
        gl::SAMPLE_ALPHA_TO_COVERAGE => "sample-alpha-to-coverage",
        gl::SAMPLE_ALPHA_TO_ONE => "sample-alpha-to-one",
        gl::SAMPLE_COVERAGE => "sample-coverage",
        gl::SAMPLE_MASK => "sample-mask",
        gl::SAMPLE_SHADING => "sample-shading",
        gl::DEPTH_CLAMP => "depth-clamp",
        gl::TEXTURE_CUBE_MAP_SEAMLESS => "texture-cube-map-seamless",
        gl::PROGRAM_POINT_SIZE => "program-point-size",
        gl::LINE_SMOOTH => "line-smooth",
        gl::POLYGON_SMOOTH => "polygon-smooth",
        gl::DEBUG_OUTPUT => "debug-output",
        _ => return None,
    })
}

pub fn primitive_name(mode: u32) -> Option<&'static str> {
    Some(match mode {
        gl::POINTS => "points",
        gl::LINES => "lines",
        gl::LINE_LOOP => "line-loop",
        gl::LINE_STRIP => "line-strip",
        gl::TRIANGLES => "triangles",
        gl::TRIANGLE_STRIP => "triangle-strip",
        gl::TRIANGLE_FAN => "triangle-fan",
        gl::LINES_ADJACENCY => "lines-adjacency",
        gl::LINE_STRIP_ADJACENCY => "line-strip-adjacency",
        gl::TRIANGLES_ADJACENCY => "triangles-adjacency",
        gl::TRIANGLE_STRIP_ADJACENCY => "triangle-strip-adjacency",
        gl::PATCHES => "patches",
        _ => return None,
    })
}

pub fn compare_name(function: u32) -> Option<&'static str> {
    Some(match function {
        gl::NEVER => "never",
        gl::LESS => "less",
        gl::EQUAL => "equal",
        gl::LEQUAL => "less-equal",
        gl::GREATER => "greater",
        gl::NOTEQUAL => "not-equal",
        gl::GEQUAL => "greater-equal",
        gl::ALWAYS => "always",
        _ => return None,
    })
}

pub fn blend_factor_name(factor: u32) -> Option<&'static str> {
    Some(match factor {
        gl::ZERO => "zero",
        gl::ONE => "one",
        gl::SRC_COLOR => "src-color",
        gl::ONE_MINUS_SRC_COLOR => "one-minus-src-color",
        gl::SRC_ALPHA => "src-alpha",
        gl::ONE_MINUS_SRC_ALPHA => "one-minus-src-alpha",
        gl::DST_ALPHA => "dst-alpha",
        gl::ONE_MINUS_DST_ALPHA => "one-minus-dst-alpha",
        gl::DST_COLOR => "dst-color",
        gl::ONE_MINUS_DST_COLOR => "one-minus-dst-color",
        gl::SRC_ALPHA_SATURATE => "src-alpha-saturate",
        gl::CONSTANT_COLOR => "constant-color",
        gl::ONE_MINUS_CONSTANT_COLOR => "one-minus-constant-color",
        gl::CONSTANT_ALPHA => "constant-alpha",
        gl::ONE_MINUS_CONSTANT_ALPHA => "one-minus-constant-alpha",
        gl::SRC1_COLOR => "src1-color",
        gl::ONE_MINUS_SRC1_COLOR => "one-minus-src1-color",
        gl::SRC1_ALPHA => "src1-alpha",
        gl::ONE_MINUS_SRC1_ALPHA => "one-minus-src1-alpha",
        _ => return None,
    })
}

pub fn blend_equation_name(equation: u32) -> Option<&'static str> {
    Some(match equation {
        gl::FUNC_ADD => "add",
        gl::FUNC_SUBTRACT => "subtract",
        gl::FUNC_REVERSE_SUBTRACT => "reverse-subtract",
        gl::MIN => "min",
        gl::MAX => "max",
        _ => return None,
    })
}

pub fn stencil_op_name(op: u32) -> Option<&'static str> {
    Some(match op {
        gl::KEEP => "keep",
        gl::ZERO => "zero",
        gl::REPLACE => "replace",
        gl::INCR => "increment",
        gl::DECR => "decrement",
        gl::INVERT => "invert",
        gl::INCR_WRAP => "increment-wrap",
        gl::DECR_WRAP => "decrement-wrap",
        _ => return None,
    })
}

pub fn logic_op_name(op: u32) -> Option<&'static str> {
    Some(match op {
        gl::CLEAR => "clear",
        gl::AND => "and",
        gl::AND_REVERSE => "and-reverse",
        gl::COPY => "copy",
        gl::AND_INVERTED => "and-inverted",
        gl::NOOP => "noop",
        gl::XOR => "xor",
        gl::OR => "or",
        gl::NOR => "nor",
        gl::EQUIV => "equiv",
        gl::INVERT => "invert",
        gl::OR_REVERSE => "or-reverse",
        gl::COPY_INVERTED => "copy-inverted",
        gl::OR_INVERTED => "or-inverted",
        gl::NAND => "nand",
        gl::SET => "set",
        _ => return None,
    })
}

pub fn cull_face_name(mode: u32) -> Option<&'static str> {
    Some(match mode {
        gl::FRONT => "front",
        gl::BACK => "back",
        gl::FRONT_AND_BACK => "front-and-back",
        _ => return None,
    })
}

pub fn polygon_mode_name(mode: u32) -> Option<&'static str> {
    Some(match mode {
        gl::POINT => "point",
        gl::LINE => "line",
        gl::FILL => "fill",
        _ => return None,
    })
}

pub fn filter_name(filter: u32) -> Option<&'static str> {
    Some(match filter {
        gl::NEAREST => "nearest",
        gl::LINEAR => "linear",
        gl::NEAREST_MIPMAP_NEAREST => "nearest-mipmap-nearest",
        gl::LINEAR_MIPMAP_NEAREST => "linear-mipmap-nearest",
        gl::NEAREST_MIPMAP_LINEAR => "nearest-mipmap-linear",
        gl::LINEAR_MIPMAP_LINEAR => "linear-mipmap-linear",
        _ => return None,
    })
}

pub fn wrap_name(wrap: u32) -> Option<&'static str> {
    Some(match wrap {
        gl::REPEAT => "repeat",
        gl::CLAMP => "clamp",
        gl::CLAMP_TO_EDGE => "clamp-to-edge",
        gl::CLAMP_TO_BORDER => "clamp-to-border",
        gl::MIRRORED_REPEAT => "mirrored-repeat",
        gl::MIRROR_CLAMP_TO_EDGE => "mirror-clamp-to-edge",
        _ => return None,
    })
}

pub fn uniform_type_name(kind: u32) -> &'static str {
    match kind {
        gl::FLOAT => "float",
        gl::FLOAT_VEC2 => "vec2",
        gl::FLOAT_VEC3 => "vec3",
        gl::FLOAT_VEC4 => "vec4",
        gl::INT => "int",
        gl::INT_VEC2 => "ivec2",
        gl::INT_VEC3 => "ivec3",
        gl::INT_VEC4 => "ivec4",
        gl::UNSIGNED_INT => "uint",
        gl::UNSIGNED_INT_VEC2 => "uvec2",
        gl::UNSIGNED_INT_VEC3 => "uvec3",
        gl::UNSIGNED_INT_VEC4 => "uvec4",
        gl::BOOL => "bool",
        gl::BOOL_VEC2 => "bvec2",
        gl::BOOL_VEC3 => "bvec3",
        gl::BOOL_VEC4 => "bvec4",
        gl::FLOAT_MAT2 => "mat2",
        gl::FLOAT_MAT3 => "mat3",
        gl::FLOAT_MAT4 => "mat4",
        gl::FLOAT_MAT2X3 => "mat2x3",
        gl::FLOAT_MAT2X4 => "mat2x4",
        gl::FLOAT_MAT3X2 => "mat3x2",
        gl::FLOAT_MAT3X4 => "mat3x4",
        gl::FLOAT_MAT4X2 => "mat4x2",
        gl::FLOAT_MAT4X3 => "mat4x3",
        gl::SAMPLER_1D => "sampler1D",
        gl::SAMPLER_2D => "sampler2D",
        gl::SAMPLER_3D => "sampler3D",
        gl::SAMPLER_CUBE => "samplerCube",
        gl::SAMPLER_1D_SHADOW => "sampler1DShadow",
        gl::SAMPLER_2D_SHADOW => "sampler2DShadow",
        gl::SAMPLER_2D_RECT => "sampler2DRect",
        gl::SAMPLER_2D_RECT_SHADOW => "sampler2DRectShadow",
        gl::SAMPLER_1D_ARRAY => "sampler1DArray",
        gl::SAMPLER_2D_ARRAY => "sampler2DArray",
        gl::SAMPLER_BUFFER => "samplerBuffer",
        gl::SAMPLER_1D_ARRAY_SHADOW => "sampler1DArrayShadow",
        gl::SAMPLER_2D_ARRAY_SHADOW => "sampler2DArrayShadow",
        gl::SAMPLER_CUBE_SHADOW => "samplerCubeShadow",
        gl::INT_SAMPLER_1D => "isampler1D",
        gl::INT_SAMPLER_2D => "isampler2D",
        gl::INT_SAMPLER_3D => "isampler3D",
        gl::INT_SAMPLER_CUBE => "isamplerCube",
        gl::INT_SAMPLER_1D_ARRAY => "isampler1DArray",
        gl::INT_SAMPLER_2D_ARRAY => "isampler2DArray",
        gl::INT_SAMPLER_BUFFER => "isamplerBuffer",
        gl::UNSIGNED_INT_SAMPLER_1D => "usampler1D",
        gl::UNSIGNED_INT_SAMPLER_2D => "usampler2D",
        gl::UNSIGNED_INT_SAMPLER_3D => "usampler3D",
        gl::UNSIGNED_INT_SAMPLER_CUBE => "usamplerCube",
        gl::SAMPLER_2D_MULTISAMPLE => "sampler2DMS",
        gl::SAMPLER_2D_MULTISAMPLE_ARRAY => "sampler2DMSArray",
        _ => "unknown",
    }
}

pub fn is_sampler_type(kind: u32) -> bool {
    matches!(
        kind,
        gl::SAMPLER_1D
            | gl::SAMPLER_2D
            | gl::SAMPLER_3D
            | gl::SAMPLER_CUBE
            | gl::SAMPLER_1D_SHADOW
            | gl::SAMPLER_2D_SHADOW
            | gl::SAMPLER_2D_RECT
            | gl::SAMPLER_2D_RECT_SHADOW
            | gl::SAMPLER_1D_ARRAY
            | gl::SAMPLER_2D_ARRAY
            | gl::SAMPLER_BUFFER
            | gl::SAMPLER_1D_ARRAY_SHADOW
            | gl::SAMPLER_2D_ARRAY_SHADOW
            | gl::SAMPLER_CUBE_SHADOW
            | gl::INT_SAMPLER_1D
            | gl::INT_SAMPLER_2D
            | gl::INT_SAMPLER_3D
            | gl::INT_SAMPLER_CUBE
            | gl::INT_SAMPLER_1D_ARRAY
            | gl::INT_SAMPLER_2D_ARRAY
            | gl::INT_SAMPLER_BUFFER
            | gl::UNSIGNED_INT_SAMPLER_1D
            | gl::UNSIGNED_INT_SAMPLER_2D
            | gl::UNSIGNED_INT_SAMPLER_3D
            | gl::UNSIGNED_INT_SAMPLER_CUBE
            | gl::SAMPLER_2D_MULTISAMPLE
            | gl::SAMPLER_2D_MULTISAMPLE_ARRAY
    )
}

pub fn vertex_type_name(kind: u32) -> &'static str {
    match kind {
        gl::BYTE => "i8",
        gl::UNSIGNED_BYTE => "u8",
        gl::SHORT => "i16",
        gl::UNSIGNED_SHORT => "u16",
        gl::INT => "i32",
        gl::UNSIGNED_INT => "u32",
        gl::HALF_FLOAT => "f16",
        gl::FLOAT => "f32",
        gl::DOUBLE => "f64",
        gl::FIXED => "fixed",
        gl::INT_2_10_10_10_REV => "i10",
        gl::UNSIGNED_INT_2_10_10_10_REV => "u10",
        gl::UNSIGNED_INT_10F_11F_11F_REV => "f11",
        _ => "?",
    }
}

pub fn buffer_target_name(target: u32) -> Option<&'static str> {
    Some(match target {
        gl::ARRAY_BUFFER => "array",
        gl::ELEMENT_ARRAY_BUFFER => "element-array",
        gl::PIXEL_PACK_BUFFER => "pixel-pack",
        gl::PIXEL_UNPACK_BUFFER => "pixel-unpack",
        gl::UNIFORM_BUFFER => "uniform",
        gl::TRANSFORM_FEEDBACK_BUFFER => "transform-feedback",
        gl::COPY_READ_BUFFER => "copy-read",
        gl::COPY_WRITE_BUFFER => "copy-write",
        gl::DRAW_INDIRECT_BUFFER => "draw-indirect",
        gl::SHADER_STORAGE_BUFFER => "shader-storage",
        gl::DISPATCH_INDIRECT_BUFFER => "dispatch-indirect",
        gl::QUERY_BUFFER => "query",
        gl::ATOMIC_COUNTER_BUFFER => "atomic-counter",
        gl::TEXTURE_BUFFER => "texture",
        _ => return None,
    })
}

pub fn barrier_bits_names(bits: u32) -> Vec<&'static str> {
    let table: &[(u32, &'static str)] = &[
        (gl::VERTEX_ATTRIB_ARRAY_BARRIER_BIT, "vertex-attrib-array"),
        (gl::ELEMENT_ARRAY_BARRIER_BIT, "element-array"),
        (gl::UNIFORM_BARRIER_BIT, "uniform"),
        (gl::TEXTURE_FETCH_BARRIER_BIT, "texture-fetch"),
        (gl::SHADER_IMAGE_ACCESS_BARRIER_BIT, "shader-image-access"),
        (gl::COMMAND_BARRIER_BIT, "command"),
        (gl::PIXEL_BUFFER_BARRIER_BIT, "pixel-buffer"),
        (gl::TEXTURE_UPDATE_BARRIER_BIT, "texture-update"),
        (gl::BUFFER_UPDATE_BARRIER_BIT, "buffer-update"),
        (gl::FRAMEBUFFER_BARRIER_BIT, "framebuffer"),
        (gl::TRANSFORM_FEEDBACK_BARRIER_BIT, "transform-feedback"),
        (gl::ATOMIC_COUNTER_BARRIER_BIT, "atomic-counter"),
        (gl::SHADER_STORAGE_BARRIER_BIT, "shader-storage"),
    ];
    if bits == gl::ALL_BARRIER_BITS {
        return vec!["all"];
    }
    table
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect()
}

pub fn framebuffer_target_name(target: u32) -> &'static str {
    match target {
        gl::READ_FRAMEBUFFER => "read",
        gl::DRAW_FRAMEBUFFER => "draw",
        _ => "both",
    }
}

pub fn attachment_name(attachment: u32) -> String {
    if (gl::COLOR_ATTACHMENT0..gl::COLOR_ATTACHMENT0 + 32).contains(&attachment) {
        format!("color{}", attachment - gl::COLOR_ATTACHMENT0)
    } else {
        match attachment {
            gl::DEPTH_ATTACHMENT => "depth".to_owned(),
            gl::STENCIL_ATTACHMENT => "stencil".to_owned(),
            gl::DEPTH_STENCIL_ATTACHMENT => "depth-stencil".to_owned(),
            other => format!("{other:#x}"),
        }
    }
}
