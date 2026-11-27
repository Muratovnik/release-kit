use super::*;

#[test]
fn a_value_is_searched_for_as_a_literal() {
    // What Python's `re.escape` returns for the same text.
    assert_eq!(escape("Some.service (x)"), r"Some\.service\ \(x\)");
    assert_eq!(escape("a-b|c*d"), r"a\-b\|c\*d");
    assert_eq!(escape("plain_text1"), "plain_text1");
    assert_eq!(escape("ä#&~"), r"ä\#\&\~");
}

#[test]
fn git_text_is_read_with_every_line_ending_a_newline() {
    assert_eq!(text(b"a\r\nb\rc\n\xff"), "a\nb\nc\n\u{fffd}");
    assert_eq!(short("0123456789abcdef"), "0123456789ab");
    assert_eq!(short("abc"), "abc");
}
