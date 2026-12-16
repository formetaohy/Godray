use lampas_image::ImageAspect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectChoice {
    Aspect(ImageAspect),
    Recombined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub mip_level: u32,
    pub array_layer: u32,
    pub sample: u32,
    pub aspect: Option<AspectChoice>,
    pub depth_slice: Option<u32>,
}

impl Selection {
    pub const fn flat() -> Self {
        Self {
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            aspect: None,
            depth_slice: None,
        }
    }
}
