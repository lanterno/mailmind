//! A PDF's first pages drawn for its preview: what is a PDF, the size a page is drawn at, and the drawing.

use mm_content::pdf::{LARGEST_SCALE, PAGES, Pages, TALLEST, WIDEST, is_pdf, render, scale};

/// A fictional PDF of `pages` pages, each `width` by `height` points, saying its number in Helvetica (one of the 14
/// fonts a PDF may name without carrying it) over a coloured block.
fn a_pdf(pages: usize, width: u32, height: u32) -> Vec<u8> {
    pdf_of(pages, width, height, &|n| {
        format!("0.2 0.4 0.8 rg 10 10 {} 20 re f BT /F1 18 Tf 10 {} Td (Page {n}) Tj ET", width - 20, height - 30)
    })
}

/// A fictional PDF of `pages` pages, each `width` by `height` points, page n drawn as `drawing(n)` says.
fn pdf_of(pages: usize, width: u32, height: u32, drawing: &dyn Fn(usize) -> String) -> Vec<u8> {
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned()];
    let kids: Vec<String> = (0..pages).map(|n| format!("{} 0 R", 3 + 2 * n)).collect();
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")));
    let font = 3 + 2 * pages;
    for n in 0..pages {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents {} 0 R \
             /Resources << /Font << /F1 {font} 0 R >> >> >>",
            4 + 2 * n
        ));
        let drawing = drawing(n + 1);
        objects.push(format!("<< /Length {} >>\nstream\n{drawing}\nendstream", drawing.len()));
    }
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned());
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (n, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", n + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    let trailer = format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    out.extend_from_slice(trailer.as_bytes());
    out
}

/// A PNG's width and height, from its header.
fn size(png: &[u8]) -> (u32, u32) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && &png[12..16] == b"IHDR", "a PNG");
    let number = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    (number(16), number(20))
}

#[test]
fn a_pdf_is_known_by_how_it_begins_never_its_name() {
    assert!(is_pdf(b"%PDF-1.7\n"));
    assert!(is_pdf(&a_pdf(1, 100, 100)));
    assert!(!is_pdf(b" %PDF-1.7"));
    assert!(!is_pdf(b"%PDF"));
    assert!(!is_pdf(b"\x89PNG\r\n\x1a\n"));
    assert!(!is_pdf(b""));
}

#[test]
fn a_page_is_drawn_to_fit_the_frame_and_never_past_four_times_its_size() {
    let letter = scale(612.0, 792.0).expect("a letter page");
    assert!((612.0 * letter - WIDEST).abs() < 0.01 && 792.0 * letter <= TALLEST);
    let ribbon = scale(100.0, 10_000.0).expect("a long ribbon");
    assert!((10_000.0 * ribbon - TALLEST).abs() < 0.01 && 100.0 * ribbon < WIDEST);
    assert_eq!(scale(20.0, 30.0), Some(LARGEST_SCALE));
}

#[test]
fn a_page_with_no_size_or_one_drawn_under_a_pixel_isnt_drawn() {
    for (width, height) in [(0.0, 100.0), (100.0, -1.0), (f32::NAN, 100.0), (f32::INFINITY, 100.0), (1e9, 1.0)] {
        assert_eq!(scale(width, height), None, "{width} by {height}");
    }
}

#[test]
fn the_first_pages_are_drawn_and_the_rest_counted() {
    let Pages { pictures, count } = render(&a_pdf(5, 612, 792)).expect("drawn");
    assert_eq!((pictures.len(), count), (PAGES, 5));
    for picture in &pictures {
        let (width, height) = size(picture);
        assert!((1199..=1200).contains(&width) && (1552..=1553).contains(&height), "{width} by {height}");
    }
    assert_ne!(pictures[0], pictures[1], "each page drawn, not the first again");
}

#[test]
fn a_short_pdf_is_drawn_whole() {
    let Pages { pictures, count } = render(&a_pdf(1, 200, 260)).expect("drawn");
    assert_eq!((pictures.len(), count), (1, 1));
    assert_eq!(size(&pictures[0]), (800, 1040));
}

#[test]
fn a_page_drawn_holds_more_than_white() {
    let blank = render(&pdf_of(1, 200, 260, &|_| String::new())).expect("a white page, drawn");
    let drawn = render(&a_pdf(1, 200, 260)).expect("drawn");
    assert_eq!(size(&blank.pictures[0]), size(&drawn.pictures[0]));
    assert!(drawn.pictures[0].len() > blank.pictures[0].len() * 2, "text and a block take more than a white page");
}

#[test]
fn what_isnt_a_pdf_that_draws_is_nothing() {
    let pdf = a_pdf(2, 200, 260);
    assert_eq!(render(b""), None);
    assert_eq!(render(b"%PDF-1.7\n"), None);
    assert_eq!(render(&[b"%PDF-1.7\n".as_slice(), &[0u8; 64]].concat()), None);
    assert_eq!(render(&pdf[..120]), None, "cut short before its first page");
    assert_eq!(render(&[b" ".as_slice(), &pdf].concat()), None, "its signature anywhere but the start");
    assert_eq!(render(b"\x89PNG\r\n\x1a\n"), None);
}

#[test]
fn a_pdf_with_no_pages_is_nothing() {
    let none = String::from_utf8_lossy(&a_pdf(1, 200, 260)).replace("/Kids [3 0 R] /Count 1", "/Kids [] /Count 0");
    assert_eq!(render(none.as_bytes()), None);
}
