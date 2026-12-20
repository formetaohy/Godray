use std::path::Path;

use lampas_image::ImageDifferenceRecord;

use crate::Error;

pub(crate) fn slot(record: &ImageDifferenceRecord) -> String {
    format!(
        "{} mip={} layer={} sample={}",
        record.aspect.name(),
        record.mip_level,
        record.array_layer,
        record.sample
    )
}

pub(crate) fn views(
    images: &[ImageDifferenceRecord],
) -> Vec<lampas_query::view::ReplayImageDifferenceView> {
    images
        .iter()
        .map(lampas_query::view::ReplayImageDifferenceView::new)
        .collect()
}

pub(crate) fn text(out: &mut String, images: &[ImageDifferenceRecord]) {
    for record in images {
        let prefix = format!(
            "#{} {}",
            record.resource,
            crate::format::quote(&slot(record))
        );
        crate::report::image_lines(out, &prefix, &record.difference);
    }
}

pub(crate) fn export_heatmaps(
    directory: &Path,
    images: &[ImageDifferenceRecord],
    force: bool,
) -> Result<usize, Error> {
    let mut written = 0usize;
    for record in images {
        if record.difference.within_tolerance {
            continue;
        }
        if written == 0 {
            std::fs::create_dir_all(directory)?;
        }
        let mut name = format!("{written:03}-{}-{}", record.resource, slot(record));
        name = name
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        let path = directory.join(format!("{name}.png"));
        if path.exists() && !force {
            return Err(Error::DestinationExists { path });
        }
        std::fs::write(&path, record.difference.heatmap_png()?)?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_image::{ImageAspect, ImageCompareOptions, ImageSlice, PixelFormat, SliceData};

    fn slices<'a>(data: &'a [u8]) -> Vec<ImageSlice<'a>> {
        vec![ImageSlice {
            aspect: ImageAspect::Color,
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            format: PixelFormat::R8G8B8A8Unorm,
            extent: [2, 1, 1],
            row_pitch: 8,
            source: None,
            data: SliceData::Borrowed(data),
        }]
    }

    #[test]
    fn export_heatmaps_writes_differing_images_and_respects_force() {
        let directory =
            std::env::temp_dir().join(format!("lampas-replay-image-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let left = [0u8, 0, 0, 255, 10, 0, 0, 255];
        let right = [4u8, 0, 0, 255, 10, 0, 0, 255];
        let records = lampas_image::compare_image_slices(
            7,
            &slices(&left),
            &slices(&right),
            ImageCompareOptions::default(),
        )
        .unwrap();
        assert_eq!(export_heatmaps(&directory, &records, false).unwrap(), 1);
        let path = directory.join("000-7-color_mip_0_layer_0_sample_0.png");
        assert_eq!(
            &std::fs::read(&path).unwrap()[..8],
            &[137, 80, 78, 71, 13, 10, 26, 10]
        );
        assert!(matches!(
            export_heatmaps(&directory, &records, false),
            Err(Error::DestinationExists { .. })
        ));
        assert_eq!(export_heatmaps(&directory, &records, true).unwrap(), 1);
        let tolerated = lampas_image::compare_image_slices(
            7,
            &slices(&left),
            &slices(&right),
            ImageCompareOptions {
                absolute_tolerance: 0.02,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert_eq!(export_heatmaps(&directory, &tolerated, true).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
