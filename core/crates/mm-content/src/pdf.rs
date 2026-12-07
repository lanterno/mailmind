//! A PDF's first pages drawn as pictures, for the preview of a stranger's PDF (`frame::of_pages`).
//!
//! A browser shows a PDF only with a viewer of its own, which a frame whose sandbox allows nothing can't run, so the
//! preview is the pages drawn here as PNGs, in the same frame and under the same policy as an image's. Drawing them
//! (`render`, under the `pdf` feature) reads the stranger's bytes: the server does it in a process of its own, with
//! its memory and time held down (`mm_server::pdf_pages`), and never in the process that serves.

/// The most pages a preview draws: enough to know the file, and the rest is the download's.
pub const PAGES: usize = 3;

/// The widest a page is drawn, in pixels: the Document Hub's frame at its widest, twice over for a sharp screen.
pub const WIDEST: f32 = 1200.0;

/// The tallest a page is drawn, in pixels: a page far taller than it is wide is drawn smaller rather than longer.
pub const TALLEST: f32 = 2400.0;

/// The most a page is enlarged: a page the size of a stamp stays small rather than blurred to the frame's width.
pub const LARGEST_SCALE: f32 = 4.0;

/// A PDF's first pages, drawn: a PNG for each of at most `PAGES` pages, and how many pages the PDF has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    pub pictures: Vec<Vec<u8>>,
    pub count: usize,
}

/// Whether these bytes are a PDF, by how they begin and never by what the sender called them: `%PDF-`, at the very
/// start, as `frame::image_type` asks an image's signature to be.
pub fn is_pdf(data: &[u8]) -> bool {
    data.starts_with(b"%PDF-")
}

/// The scale a page `width` by `height` points is drawn at, to fit `WIDEST` and `TALLEST` and at most `LARGEST_SCALE`;
/// none for a page that has no size, or would be drawn less than a pixel either way.
pub fn scale(width: f32, height: f32) -> Option<f32> {
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return None;
    }
    let scale = (WIDEST / width).min(TALLEST / height).min(LARGEST_SCALE);
    (width * scale >= 1.0 && height * scale >= 1.0).then_some(scale)
}

/// The first pages of `data` drawn, white behind them; none for what isn't a PDF, or one that can't be read (a
/// damaged one, or one locked with a password) or has no page that draws. The renderer forbids unsafe code, but the
/// libraries it decodes with have some, so only a child process calls this (`mm_server::pdf_pages`); should it ever
/// panic, that is a PDF that can't be drawn.
#[cfg(feature = "pdf")]
pub fn render(data: &[u8]) -> Option<Pages> {
    if !is_pdf(data) {
        return None;
    }
    std::panic::catch_unwind(|| drawn(data)).ok().flatten()
}

#[cfg(feature = "pdf")]
fn drawn(data: &[u8]) -> Option<Pages> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let pdf = Pdf::new(data.to_vec()).ok()?;
    let pages = pdf.pages();
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();
    let mut pictures = Vec::new();
    for page in pages.iter().take(PAGES) {
        let (width, height) = page.render_dimensions();
        let scale = scale(width, height)?;
        let drawing = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let pixmap = hayro::render(page, &cache, &settings, &RenderSettings::default(), &drawing);
        pictures.push(pixmap.into_png().ok()?);
    }
    (!pictures.is_empty()).then(|| Pages { pictures, count: pages.len() })
}
