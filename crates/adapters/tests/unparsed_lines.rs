use rhumbly_adapters::{
    AdapterError, ExtractLimits, LineRange, MAX_UNPARSED_RANGES, unparsed_lines,
};
use rhumbly_core::Language;
use std::time::Duration;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn touching_and_apart_errors_merge_and_separate_ranges() -> TestResult {
    let source = concat!(
        "fn ok_first() {}\n",
        "fn broken_a() { let x = ; }\n",
        "fn broken_b() { let y = ; }\n",
        "fn ok_middle() {}\n",
        "fn broken_c() { let z = ; }\n",
        "fn ok_last() {}\n",
    );
    let result = unparsed_lines(Language::Rust, source.as_bytes(), &ExtractLimits::default())?;
    assert!(!result.truncated);
    assert_eq!(
        result.ranges,
        vec![
            LineRange { start: 2, end: 3 },
            LineRange { start: 5, end: 5 },
        ]
    );
    Ok(())
}

#[test]
fn forty_broken_lines_cap_at_twenty_ranges_and_mark_truncated() -> TestResult {
    let mut source = String::new();
    for idx in 0..40 {
        source.push_str(&format!(
            "fn broken_{idx}() {{ let x = ; }}\nfn ok_{idx}() {{}}\n"
        ));
    }
    let result = unparsed_lines(Language::Rust, source.as_bytes(), &ExtractLimits::default())?;
    assert_eq!(result.ranges.len(), MAX_UNPARSED_RANGES);
    assert!(result.truncated);
    assert_eq!(result.ranges[0], LineRange { start: 1, end: 1 });
    assert_eq!(result.ranges[1], LineRange { start: 3, end: 3 });
    assert_eq!(result.ranges[19], LineRange { start: 39, end: 39 });
    Ok(())
}

#[test]
fn crlf_multibyte_and_last_line_without_newline_report_exact_lines() -> TestResult {
    let source = concat!(
        "// café 🚀 line 1\r\n",
        "fn ok_αβγ() {}\r\n",
        "// 日本語 comment\r\n",
        "fn broken_eof( {",
    );
    let result = unparsed_lines(Language::Rust, source.as_bytes(), &ExtractLimits::default())?;
    assert!(!result.truncated);
    assert_eq!(result.ranges, vec![LineRange { start: 4, end: 4 }]);
    Ok(())
}

#[test]
fn missing_node_reports_exact_line() -> TestResult {
    let source = "fn ok() {\n    let x = 1\n}\n";
    let result = unparsed_lines(Language::Rust, source.as_bytes(), &ExtractLimits::default())?;
    assert!(!result.truncated);
    assert_eq!(result.ranges, vec![LineRange { start: 2, end: 2 }]);
    Ok(())
}

#[test]
fn valid_file_reports_no_unparsed_lines() -> TestResult {
    let source = "fn ok() { helper(); }\nfn helper() {}\n";
    let result = unparsed_lines(Language::Rust, source.as_bytes(), &ExtractLimits::default())?;
    assert!(result.ranges.is_empty());
    assert!(!result.truncated);
    Ok(())
}

#[test]
fn limits_hit_returns_adapter_error() {
    let source = b"fn broken( {\n";
    let too_small = ExtractLimits {
        max_input_bytes: 2,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        unparsed_lines(Language::Rust, source, &too_small),
        Err(AdapterError::InputTooLarge)
    ));
    let zero_timeout = ExtractLimits {
        timeout: Duration::ZERO,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        unparsed_lines(Language::Rust, source, &zero_timeout),
        Err(AdapterError::Timeout)
    ));
}
