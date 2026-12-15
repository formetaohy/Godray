use lampas_core::GraphicsApi;

#[test]
fn graphics_api_codes_round_trip_names_and_reject_unknown_codes() {
    let cases = [
        (GraphicsApi::Vulkan, 0_u8, "Vulkan"),
        (GraphicsApi::Direct3D12, 1, "Direct3D 12"),
        (GraphicsApi::Metal, 2, "Metal"),
        (GraphicsApi::Direct3D11, 3, "Direct3D 11"),
    ];
    for (api, code, name) in cases {
        assert_eq!(api.code(), code);
        assert_eq!(GraphicsApi::from_code(code), Some(api));
        assert_eq!(api.name(), name);
        assert_eq!(api.to_string(), name);
    }
    for code in [4_u8, 5, 127, u8::MAX] {
        assert_eq!(GraphicsApi::from_code(code), None);
    }
}
