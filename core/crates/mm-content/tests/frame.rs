//! A body as the document its frame loads, and an image or a PDF's pages drawn as the document its preview loads.

use mm_content::frame::{base64, escape, image_type, is_designed, of_html, of_image, of_pages, of_text};
use mm_content::pdf::Pages;

const HEAD: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><base target=\"_blank\"></head>";

#[test]
fn base64_is_standard_and_padded() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
}

#[test]
fn escape_takes_the_three_marks_and_both_quotes() {
    assert_eq!(escape(r#"<a href="x">Lin's & co</a>"#), "&lt;a href=&quot;x&quot;&gt;Lin&#x27;s &amp; co&lt;/a&gt;");
}

#[test]
fn text_is_escaped_whole_and_nothing_says_so() {
    assert_eq!(of_text(Some("1 < 2\r\n")), format!("{HEAD}<body><pre>1 &lt; 2\r\n</pre></body></html>"));
    assert_eq!(of_text(None), format!("{HEAD}<body><pre>(no content)</pre></body></html>"));
    assert_eq!(of_text(Some("")), of_text(None));
}

#[test]
fn html_goes_in_as_it_is() {
    assert_eq!(of_html(Some("<p>Hi</p>")), format!("{HEAD}<body><p>Hi</p></body></html>"));
    assert_eq!(of_html(None), format!("{HEAD}<body></body></html>"));
}

#[test]
fn an_image_is_known_by_its_bytes_never_its_name() {
    assert_eq!(image_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
    assert_eq!(image_type(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
    assert_eq!(image_type(b"GIF89a.."), Some("image/gif"));
    assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
    assert_eq!(image_type(b"RIFF\0\0\0\0WAVE"), None);
    assert_eq!(image_type(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), None);
    assert_eq!(image_type(b""), None);
}

#[test]
fn a_preview_carries_its_image() {
    let doc = of_image(b"GIF89a", "image/gif");
    assert!(doc.starts_with("<!doctype html>"));
    assert!(doc.ends_with("<body><img alt=\"\" src=\"data:image/gif;base64,R0lGODlh\"></body></html>"));
}

fn pages(shown: u8, count: usize) -> Pages {
    Pages { pictures: (0..shown).map(|n| vec![0x89, b'P', b'N', b'G', n]).collect(), count }
}

#[test]
fn a_pdfs_pages_are_each_a_picture_in_the_document() {
    let doc = of_pages(&pages(2, 2));
    assert!(doc.starts_with("<!doctype html>"));
    assert!(doc.contains(&format!("<img alt=\"Page 1\" src=\"data:image/png;base64,{}\">", base64(b"\x89PNG\x00"))));
    assert!(doc.contains(&format!("<img alt=\"Page 2\" src=\"data:image/png;base64,{}\">", base64(b"\x89PNG\x01"))));
    assert_eq!(doc.matches("<img").count(), 2);
    assert!(!doc.contains("<p>"), "every page is shown, so nothing is said of the rest");
    assert!(!doc.contains("<script") && !doc.contains("src=\"http") && !doc.contains("url("));
}

#[test]
fn a_pdf_with_more_pages_says_how_many_the_download_holds() {
    assert!(of_pages(&pages(3, 12)).contains("<p>Pages 1\u{2013}3 of 12. Download it to see the rest.</p>"));
    assert!(of_pages(&pages(1, 4)).contains("<p>Page 1 of 4. Download it to see the rest.</p>"));
}

#[test]
fn a_mail_laid_out_by_its_sender_is_designed() {
    assert!(is_designed("<style>.card{padding:8px}</style><div class=\"card\">Hello</div>"));
    assert!(is_designed("<table WIDTH=\"600\"><tr><td>Receipt</td></tr></table>"));
    assert!(is_designed("<table style=\"width:100%\"><tr><td>News</td></tr></table>"));
    assert!(is_designed("<table\n  class=\"outer\"\n  width=\"640\"><tr><td>News</td></tr></table>"));
    assert!(is_designed("<div style=\"background-color:#102030;color:#fff\">Sale</div>"));
    assert!(is_designed("<div style=\"background:#102030\">Sale</div>"));
    assert!(is_designed("<table><tr><td bgcolor=\"#102030\">Sale</td></tr></table>"));
    assert!(is_designed("<center><b>Welcome</b></center>"));
}

#[test]
fn a_letter_is_not_designed() {
    assert!(!is_designed("<div dir=\"ltr\">See you on <b>Saturday</b>.</div>"));
    assert!(!is_designed("<p>Thanks,</p><table><tr><td>Ren</td><td>Kumo Studio</td></tr></table>"));
    assert!(!is_designed("<blockquote>On Tue, Hana wrote:<br>Happy with v2.</blockquote>"));
    assert!(!is_designed("<p>The table's widths were fine.</p>"));
    assert!(!is_designed(""));
}

#[test]
fn only_a_mails_start_says_it_is_designed() {
    assert!(!is_designed(&format!("{}<style>p{{}}</style>", "<p>word</p>".repeat(7000))));
    // A read that would end inside a character stops before it.
    assert!(!is_designed(&format!("{}\u{e9}<style>", "a".repeat(65_535))));
    assert!(is_designed(&format!("{}\u{e9}<style>", "a".repeat(65_000))));
}
