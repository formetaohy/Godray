use std::collections::BTreeMap;

use godray_image::PixelFormat;

pub(crate) trait VertexInputElement {
    fn format(&self) -> u32;
    fn input_slot(&self) -> u32;
    fn aligned_byte_offset(&self) -> u32;
    fn input_slot_class(&self) -> u32;
    fn instance_data_step_rate(&self) -> u32;
    fn semantic_name(&self) -> &str;
    fn semantic_index(&self) -> u32;
}

impl VertexInputElement for godray_model::direct3d::InputElement {
    fn format(&self) -> u32 {
        self.format
    }

    fn input_slot(&self) -> u32 {
        self.input_slot
    }

    fn aligned_byte_offset(&self) -> u32 {
        self.aligned_byte_offset
    }

    fn input_slot_class(&self) -> u32 {
        self.input_slot_class
    }

    fn instance_data_step_rate(&self) -> u32 {
        self.instance_data_step_rate
    }

    fn semantic_name(&self) -> &str {
        &self.semantic_name
    }

    fn semantic_index(&self) -> u32 {
        self.semantic_index
    }
}

impl VertexInputElement for godray_model::direct3d11::InputElement {
    fn format(&self) -> u32 {
        self.format
    }

    fn input_slot(&self) -> u32 {
        self.input_slot
    }

    fn aligned_byte_offset(&self) -> u32 {
        self.aligned_byte_offset
    }

    fn input_slot_class(&self) -> u32 {
        self.input_slot_class
    }

    fn instance_data_step_rate(&self) -> u32 {
        self.instance_data_step_rate
    }

    fn semantic_name(&self) -> &str {
        &self.semantic_name
    }

    fn semantic_index(&self) -> u32 {
        self.semantic_index
    }
}

pub(crate) fn vertex_input_lines<E: VertexInputElement>(elements: &[E], extra: &mut Vec<String>) {
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    for (location, element) in elements.iter().enumerate() {
        let offset = if element.aligned_byte_offset() == u32::MAX {
            *next_offset.entry(element.input_slot()).or_insert(0)
        } else {
            element.aligned_byte_offset()
        };
        let pixel_format = PixelFormat::from_dxgi_code(element.format());
        let format = pixel_format.map_or_else(
            || format!("{:#x}", element.format()),
            |format| format.bare_name().to_owned(),
        );
        let bytes = pixel_format.map_or(0, |format| format.block().bytes);
        next_offset.insert(element.input_slot(), offset.saturating_add(bytes));
        extra.push(format!(
            "vertexInput {location} binding={} format={format} offset={offset} step={} rate={} semantic={}{}",
            element.input_slot(),
            element.input_slot_class(),
            element.instance_data_step_rate(),
            element.semantic_name(),
            element.semantic_index()
        ));
    }
}
