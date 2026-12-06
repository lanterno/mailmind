//! A PDF's first pages drawn by `mailmind-server pdf-pages`, the server started again by itself: what it hands back,
//! and the memory it is held to, which a PDF asking for more ends it at rather than taking.

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::time::Instant;

use mm_content::pdf::{PAGES, Pages};
use mm_server::pdf_pages::{MEMORY, SUBCOMMAND, TIME, decode, encode};

/// A fictional PDF of `pages` pages, 200 by 260 points, each with `contents` as its drawing, and `filter` named in its
/// stream's dictionary where given.
fn pdf_of(pages: usize, contents: &[u8], filter: &str) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()];
    let kids: Vec<String> = (0..pages).map(|n| format!("{} 0 R", 3 + 2 * n)).collect();
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")).into_bytes());
    for n in 0..pages {
        objects.push(
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 260] /Contents {} 0 R >>", 4 + 2 * n).into_bytes(),
        );
        let mut stream = format!("<< /Length {}{filter} >>\nstream\n", contents.len()).into_bytes();
        stream.extend_from_slice(contents);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (n, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", n + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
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

/// Bits written least significant first, as deflate packs them.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u64, count: u32) {
        self.held |= value << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code, which deflate packs from its most significant bit.
    fn code(&mut self, code: u64, count: u32) {
        let reversed = (0..count).fold(0, |acc, bit| (acc << 1) | ((code >> bit) & 1));
        self.put(reversed, count);
    }

    fn done(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.held as u8);
        }
        self.out
    }
}

/// Raw deflate holding `size` zero bytes and nothing else, in about 13 bits for every 258 of them: one literal zero,
/// then copies of the 258 bytes before, in one block of the fixed codes.
fn zeros_deflated(size: usize) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(1, 1); // the last block
    bits.put(1, 2); // of the fixed codes
    bits.code(0x30, 8); // the literal 0
    let mut written = 1;
    while written + 258 <= size {
        bits.code(0xc5, 8); // a copy of 258 bytes (code 285)
        bits.code(0, 5); // from one byte back
        written += 258;
    }
    bits.code(0, 7); // the end of the block (code 256)
    bits.done()
}

/// `mailmind-server pdf-pages`, handed `pdf`.
fn child(pdf: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mailmind-server"))
        .arg(SUBCOMMAND)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    let mut input = child.stdin.take().expect("its input");
    let pdf = pdf.to_vec();
    let writing = std::thread::spawn(move || {
        let _ = input.write_all(&pdf);
    });
    let output = child.wait_with_output().expect("the child ends");
    writing.join().expect("written");
    output
}

#[test]
fn the_pictures_come_back_as_they_were_sent() {
    let pages = Pages { pictures: vec![b"one".to_vec(), Vec::new(), vec![0; 300]], count: 9 };
    assert_eq!(decode(&encode(&pages)), Some(pages));
    let one = Pages { pictures: vec![b"\x89PNG".to_vec()], count: 1 };
    assert_eq!(decode(&encode(&one)), Some(one));
}

#[test]
fn an_answer_that_isnt_one_is_nothing() {
    let sent = encode(&Pages { pictures: vec![b"page".to_vec()], count: 2 });
    assert_eq!(decode(&[]), None);
    assert_eq!(decode(&sent[..sent.len() - 1]), None, "cut short");
    assert_eq!(decode(&[sent.as_slice(), b"x"].concat()), None, "with more after");
    let pictures = |shown: u32, count: u32| [count.to_le_bytes(), shown.to_le_bytes()].concat();
    assert_eq!(decode(&pictures(0, 0)), None, "no picture");
    assert_eq!(decode(&pictures(1, 0)), None, "more pictures than pages");
    let many = u32::try_from(PAGES + 1).expect("a few");
    let mut over = pictures(many, many);
    for _ in 0..many {
        over.extend_from_slice(&0u32.to_le_bytes());
    }
    assert_eq!(decode(&over), None, "more pictures than a preview draws");
    let mut long = pictures(1, 1);
    long.extend_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode(&long), None, "a picture longer than the answer");
}

#[test]
fn the_child_draws_the_first_pages_and_counts_the_rest() {
    let drawing = b"0.2 0.4 0.8 rg 10 10 180 20 re f";
    let output = child(&pdf_of(PAGES + 2, drawing, ""));
    assert!(output.status.success());
    let pages = decode(&output.stdout).expect("its answer");
    assert_eq!((pages.pictures.len(), pages.count), (PAGES, PAGES + 2));
    assert!(pages.pictures.iter().all(|p| p.starts_with(b"\x89PNG\r\n\x1a\n")));
}

#[test]
fn the_child_draws_nothing_of_what_isnt_a_pdf_that_draws() {
    for data in [b"".as_slice(), b"%PDF-1.7\n", b"\x89PNG\r\n\x1a\n", b"<script>parent.pwned=1</script>"] {
        let output = child(data);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn a_pdf_that_asks_for_more_memory_than_the_child_holds_ends_it() {
    // A gigabyte of zeros in a page's drawing, in a few megabytes of deflate: what the child would hold to read it is
    // twice its limit.
    let unpacked = 2 * MEMORY;
    let bomb = pdf_of(1, &zeros_deflated(unpacked), " /Filter /FlateDecode");
    assert!(bomb.len() < 10 << 20, "a PDF a preview takes, at {} bytes", bomb.len());
    let started = Instant::now();
    let output = child(&bomb);
    assert!(!output.status.success(), "drawn, holding a gigabyte");
    assert!(output.stdout.is_empty());
    assert!(started.elapsed() < TIME, "ended at its limit, not at its time");
}
