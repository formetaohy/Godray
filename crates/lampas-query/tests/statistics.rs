use lampas_core::ObjectId;
use lampas_image::{ChannelStatistics, ImageAspect, ImageStatistics, PixelFormat};
use lampas_model::ContentStage;
use lampas_query::adapter::query_report::statistics_text;
use lampas_query::statistics::{Statistics, StatisticsData, buffer_statistics};
use lampas_query::{AspectChoice, Selection};

#[test]
fn buffer_statistics_count_values_and_empty_buffers() {
    let stats = buffer_statistics(&[0, 255, 255, 7]);
    assert_eq!(stats.bytes, 4);
    assert_eq!(stats.nonzero, 3);
    assert_eq!(stats.min, Some(0));
    assert_eq!(stats.max, Some(255));
    assert_eq!(stats.mean, Some(517.0 / 4.0));
    assert_eq!(stats.distinct, 3);
    let empty = buffer_statistics(&[]);
    assert_eq!(empty.distinct, 0);
    assert_eq!(empty.nonzero, 0);
    assert_eq!(empty.min, None);
    assert_eq!(empty.max, None);
    assert_eq!(empty.mean, None);
}

#[test]
fn statistics_text_formats_buffer_and_image_reports() {
    let buffer = Statistics {
        resource: ObjectId::from_raw(3),
        kind: "buffer".to_owned(),
        name: "constants".to_owned(),
        stage: ContentStage::Start,
        event: None,
        selection: Selection::flat(),
        data: StatisticsData::Buffer(buffer_statistics(&[1, 2, 2, 4])),
    };
    assert_eq!(
        statistics_text(&buffer),
        "resource 3 buffer constants stage=start bytes=4B\nmin=1 max=4 mean=2.25 nonzero=4 distinct=3\n"
    );
    let image = Statistics {
        resource: ObjectId::from_raw(4),
        kind: "texture2d".to_owned(),
        name: String::new(),
        stage: ContentStage::End,
        event: None,
        selection: Selection {
            mip_level: 1,
            array_layer: 2,
            sample: 0,
            aspect: Some(AspectChoice::Aspect(ImageAspect::Color)),
            depth_slice: None,
        },
        data: StatisticsData::Image(ImageStatistics {
            format: PixelFormat::R8Unorm,
            aspect: ImageAspect::Color,
            extent: [2, 1, 1],
            pixels: 2,
            nonzero_pixels: 1,
            bounds: Some(([1, 0, 0], [1, 0, 0])),
            channels: vec![ChannelStatistics {
                name: "r",
                finite: 2,
                nonzero: 1,
                nan: 0,
                positive_infinity: 0,
                negative_infinity: 0,
                min: Some(0.0),
                max: Some(0.5),
                mean: Some(0.25),
            }],
        }),
    };
    assert_eq!(
        statistics_text(&image),
        "resource 4 texture2d - stage=end format=VK_FORMAT_R8_UNORM aspect=color extent=2x1x1 mip=1 layer=2 sample=0\npixels=2 nonzeroPixels=1 bounds=1,0,0..1,0,0\nchannel r min=0 max=0.5 mean=0.25 nonzero=1 nan=0 posInf=0 negInf=0\n"
    );
    let mut event_image = image;
    event_image.event = Some(47);
    assert!(
        statistics_text(&event_image)
            .starts_with("resource 4 texture2d - event=47 format=VK_FORMAT_R8_UNORM "),
        "{}",
        statistics_text(&event_image)
    );
}
