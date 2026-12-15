use lampas_cli::format::{bytes, decimal, duration, flag, layout, list, quote, short};

#[test]
fn formatting_helpers_cover_units_promotion_quoting_and_layouts() {
    let sizes = [
        (0, "0B"),
        (1, "1B"),
        (1023, "1023B"),
        (1024, "1KiB"),
        (1126, "1.1KiB"),
        (1536, "1.5KiB"),
        (5 * 1024 * 1024, "5MiB"),
        (1024 * 1024 - 1, "1MiB"),
        (1023 * 1024, "1023KiB"),
        (1024_u64.pow(3), "1GiB"),
        (1024_u64.pow(4), "1TiB"),
        (1024_u64.pow(5), "1024TiB"),
    ];
    for (value, expected) in sizes {
        assert_eq!(bytes(value), expected, "bytes({value})");
    }
    let durations = [
        (0, "0ns"),
        (999, "999ns"),
        (1000, "1us"),
        (1500, "1.5us"),
        (12_500, "12.5us"),
        (999_949, "999.9us"),
        (999_999, "1ms"),
        (2_500_000, "2.5ms"),
        (999_999_999, "1s"),
        (1_500_000_000, "1.5s"),
        (61_250_000_000, "61.25s"),
    ];
    for (value, expected) in durations {
        assert_eq!(duration(value), expected, "duration({value})");
    }
    let decimals = [
        (1.0, 1, "1"),
        (1.5, 2, "1.5"),
        (0.5, 2, "0.5"),
        (0.0, 2, "0"),
        (100.0, 2, "100"),
        (12.34, 1, "12.3"),
        (12.36, 1, "12.4"),
        (1.6, 0, "2"),
        (-1.5, 1, "-1.5"),
    ];
    for (value, places, expected) in decimals {
        assert_eq!(
            decimal(value, places),
            expected,
            "decimal({value}, {places})"
        );
    }
    let shorts = [
        (2.0, "2"),
        (-3.0, "-3"),
        (2.5, "2.5"),
        (2.567, "2.57"),
        (0.126, "0.13"),
        (1e15, "1000000000000000"),
    ];
    for (value, expected) in shorts {
        assert_eq!(short(value), expected, "short({value})");
    }
    let quoted = [
        ("", "-"),
        ("abc", "abc"),
        ("a/b-c_d.txt", "a/b-c_d.txt"),
        ("it's", "it's"),
        ("a b", "\"a b\""),
        ("a\"b", "\"a\\\"b\""),
        ("a\nb\tc\r", "\"a\\nb\\tc\\r\""),
        ("a\u{1}b", "\"a\u{1}b\""),
    ];
    for (value, expected) in quoted {
        assert_eq!(quote(value), expected, "quote({value:?})");
    }
    assert_eq!(list(&[]), "-");
    assert_eq!(list(&["only".to_owned()]), "only");
    assert_eq!(list(&["a".to_owned(), "b".to_owned()]), "a,b");
    assert_eq!(list(&[String::new()]), "");
    assert_eq!(flag(true), 1);
    assert_eq!(flag(false), 0);
    assert_eq!(layout(None, None), "-");
    assert_eq!(layout(Some(0), None), "-");
    assert_eq!(layout(None, Some(0)), "UNDEFINED");
    assert_eq!(layout(None, Some(1)), "GENERAL");
    assert_eq!(layout(Some(0), Some(1)), "UNDEFINED>GENERAL");
    assert_eq!(layout(None, Some(u32::MAX)), "?");
    assert_eq!(layout(Some(u32::MAX), Some(u32::MAX)), "?>?");
}
