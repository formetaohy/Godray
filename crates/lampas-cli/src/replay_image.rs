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
