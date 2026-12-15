pub use lampas_query_adapter::format::{bytes, decimal, duration, flag, list, quote, short};

pub fn layout(previous: Option<u32>, next: Option<u32>) -> String {
    match (previous, next) {
        (Some(previous), Some(next)) => format!(
            "{}>{}",
            lampas_model::vulkan::names::image_layout(previous).unwrap_or("?"),
            lampas_model::vulkan::names::image_layout(next).unwrap_or("?")
        ),
        (_, Some(next)) => lampas_model::vulkan::names::image_layout(next)
            .unwrap_or("?")
            .to_owned(),
        _ => "-".to_owned(),
    }
}

pub fn access(value: lampas_frame::ResourceAccess) -> &'static str {
    use lampas_frame::ResourceAccess;
    match value {
        ResourceAccess::Read => "R",
        ResourceAccess::Write => "W",
        ResourceAccess::ReadWrite => "RW",
    }
}

pub fn span(value: lampas_frame::ResourceSpan) -> String {
    value.describe()
}
