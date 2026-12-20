use std::fmt::Write as _;

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentStage;
use serde::{Serialize, Serializer};
use thiserror::Error;

use crate::Selection;
use crate::adapter::format::{quote, short};
use crate::history::HistoryReading;
use crate::statistics::SelectionView;

pub const MAX_REGION_TEXELS: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RegionError {
    #[error("texel region width and height must be at least 1")]
    Empty,
    #[error("texel region covers {count} texels, exceeding the limit of {limit}")]
    TooLarge { count: u64, limit: u32 },
    #[error("texel coordinate {x},{y} is outside the selected subresource extent {width}x{height}")]
    PointOutside {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    #[error(
        "texel region {x},{y} {width}x{height} exceeds the selected subresource extent {extent_width}x{extent_height}"
    )]
    Outside {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        extent_width: u32,
        extent_height: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TexelRegionView {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexelRegion {
    Point {
        x: u32,
        y: u32,
    },
    Rect {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
}

impl TexelRegion {
    pub const fn point(x: u32, y: u32) -> Self {
        Self::Point { x, y }
    }

    pub const fn rect(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self::Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn view(self) -> TexelRegionView {
        match self {
            Self::Point { x, y } => TexelRegionView {
                x,
                y,
                width: 1,
                height: 1,
            },
            Self::Rect {
                x,
                y,
                width,
                height,
            } => TexelRegionView {
                x,
                y,
                width,
                height,
            },
        }
    }

    pub fn coordinates(self, extent: [u32; 3]) -> Result<Vec<(u32, u32)>, RegionError> {
        match self {
            Self::Point { x, y } => {
                if x >= extent[0] || y >= extent[1] {
                    return Err(RegionError::PointOutside {
                        x,
                        y,
                        width: extent[0],
                        height: extent[1],
                    });
                }
                Ok(vec![(x, y)])
            }
            Self::Rect {
                x,
                y,
                width,
                height,
            } => {
                if width == 0 || height == 0 {
                    return Err(RegionError::Empty);
                }
                let count = u64::from(width) * u64::from(height);
                if count > u64::from(MAX_REGION_TEXELS) {
                    return Err(RegionError::TooLarge {
                        count,
                        limit: MAX_REGION_TEXELS,
                    });
                }
                if u64::from(x) + u64::from(width) > u64::from(extent[0])
                    || u64::from(y) + u64::from(height) > u64::from(extent[1])
                {
                    return Err(RegionError::Outside {
                        x,
                        y,
                        width,
                        height,
                        extent_width: extent[0],
                        extent_height: extent[1],
                    });
                }
                let mut coordinates = Vec::with_capacity(count as usize);
                for offset_y in 0..height {
                    for offset_x in 0..width {
                        coordinates.push((x + offset_x, y + offset_y));
                    }
                }
                Ok(coordinates)
            }
        }
    }
}

fn serialize_bytes<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    crate::serde_support::HexBytes(bytes).serialize(serializer)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TexelSample {
    pub x: u32,
    pub y: u32,
    pub channels: u8,
    pub value: [f64; 4],
    #[serde(serialize_with = "serialize_bytes")]
    pub bytes: Vec<u8>,
}

impl TexelSample {
    pub fn new(x: u32, y: u32, aspect: ImageAspect, reading: &HistoryReading) -> Self {
        let channels = match reading.channels() {
            0 => match aspect {
                ImageAspect::Color => 4,
                _ => 1,
            },
            channels => channels,
        };
        Self {
            x,
            y,
            channels,
            value: reading.value(),
            bytes: reading.bytes().to_vec(),
        }
    }

    pub fn hex_bytes(&self) -> String {
        self.bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct TexelData {
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub region: TexelRegionView,
    pub samples: Vec<TexelSample>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TexelView {
    pub frame: u32,
    pub resource: u32,
    pub kind: String,
    pub name: String,
    pub stage: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<u32>,
    pub selection: SelectionView,
    pub format: String,
    pub aspect: String,
    #[serde(skip)]
    aspect_kind: ImageAspect,
    pub extent: [u32; 3],
    pub region: TexelRegionView,
    pub samples: Vec<TexelSample>,
}

impl TexelView {
    pub fn new(
        frame: u32,
        resource: ObjectId,
        kind: impl Into<String>,
        name: impl Into<String>,
        stage: ContentStage,
        event: Option<u32>,
        selection: Selection,
        data: TexelData,
    ) -> Self {
        Self {
            frame,
            resource: resource.raw(),
            kind: kind.into(),
            name: name.into(),
            stage: stage.name(),
            event,
            selection: SelectionView::new(selection),
            format: data.format.name().to_owned(),
            aspect: data.aspect.name().to_owned(),
            aspect_kind: data.aspect,
            extent: data.extent,
            region: data.region,
            samples: data.samples,
        }
    }
}

fn value_text(sample: &TexelSample, aspect: ImageAspect) -> String {
    match aspect {
        ImageAspect::Color => format!(
            "({},{},{},{})",
            short(sample.value[0]),
            short(sample.value[1]),
            short(sample.value[2]),
            short(sample.value[3])
        ),
        ImageAspect::Depth => short(sample.value[0]),
        ImageAspect::Stencil => format!("{}", sample.value[0].round() as i64),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            let channels = usize::from(sample.channels).clamp(1, 4);
            let parts: Vec<String> = sample.value[..channels]
                .iter()
                .map(|value| short(*value))
                .collect();
            format!("({})", parts.join(","))
        }
    }
}

pub fn texel_text(view: &TexelView) -> String {
    let name = if view.name.is_empty() {
        "-".to_owned()
    } else {
        quote(&view.name)
    };
    let aspect = view.aspect_kind;
    let mut out = format!(
        "texel frame={} resource={} {} {} stage={} event={} format={} aspect={} extent={}x{}x{} mip={} layer={} sample={} region={},{},{}x{} samples={}\n",
        view.frame,
        view.resource,
        view.kind,
        name,
        view.stage,
        view.event
            .map_or_else(|| "-".to_owned(), |value| value.to_string()),
        view.format,
        view.aspect,
        view.extent[0],
        view.extent[1],
        view.extent[2],
        view.selection.mip_level,
        view.selection.array_layer,
        view.selection.sample,
        view.region.x,
        view.region.y,
        view.region.width,
        view.region.height,
        view.samples.len()
    );
    for sample in &view.samples {
        let _ = writeln!(
            out,
            "sample x={} y={} channels={} value={} bytes={}",
            sample.x,
            sample.y,
            sample.channels,
            value_text(sample, aspect),
            sample.hex_bytes()
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_validates_bounds_size_and_limit() {
        assert_eq!(
            TexelRegion::point(1, 2).coordinates([4, 5, 1]).unwrap(),
            vec![(1, 2)]
        );
        assert_eq!(
            TexelRegion::rect(1, 1, 2, 2)
                .coordinates([4, 5, 1])
                .unwrap(),
            vec![(1, 1), (2, 1), (1, 2), (2, 2)]
        );
        assert_eq!(
            TexelRegion::rect(0, 0, 0, 1)
                .coordinates([4, 5, 1])
                .unwrap_err(),
            RegionError::Empty
        );
        assert!(matches!(
            TexelRegion::rect(0, 0, 65, 64).coordinates([100, 100, 1]),
            Err(RegionError::TooLarge { .. })
        ));
        assert!(matches!(
            TexelRegion::rect(3, 0, 2, 1).coordinates([4, 5, 1]),
            Err(RegionError::Outside { .. })
        ));
        assert!(matches!(
            TexelRegion::point(4, 0).coordinates([4, 5, 1]),
            Err(RegionError::PointOutside { .. })
        ));
    }

    #[test]
    fn view_serializes_samples_and_formats_text() {
        let reading = HistoryReading::new(&[1, 2, 3, 4], [0.1, 0.2, 0.3, 1.0], 0);
        let sample = TexelSample::new(2, 3, ImageAspect::Color, &reading);
        assert_eq!(sample.channels, 4);
        assert_eq!(sample.hex_bytes(), "01020304");
        let view = TexelView::new(
            5,
            ObjectId::from_raw(9),
            "texture",
            "albedo",
            ContentStage::End,
            None,
            Selection::flat(),
            TexelData {
                format: PixelFormat::R8G8B8A8Unorm,
                aspect: ImageAspect::Color,
                extent: [16, 16, 1],
                region: TexelRegion::point(2, 3).view(),
                samples: vec![sample],
            },
        );
        let text = texel_text(&view);
        assert!(text.contains("texel frame=5 resource=9 texture albedo stage=end"));
        assert!(text.contains("sample x=2 y=3 channels=4 value=(0.1,0.2,0.3,1) bytes=01020304"));
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["samples"][0]["bytes"], "01020304");
        assert_eq!(json["samples"][0]["value"][0], 0.1);
        assert_eq!(json["region"]["width"], 1);
    }
}
