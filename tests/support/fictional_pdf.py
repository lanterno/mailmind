"""A fictional PDF, built byte by byte for a test: pages of a size, each saying its number in Helvetica (one of the 14
fonts a PDF may name without carrying it) over a coloured block, so a page drawn is plainly not blank."""


def a_pdf(pages=1, width=200, height=260):
    """A PDF of `pages` pages, each `width` by `height` points."""
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>"]
    kids = " ".join(f"{3 + 2 * n} 0 R" for n in range(pages))
    objects.append(f"<< /Type /Pages /Kids [{kids}] /Count {pages} >>".encode())
    font = 3 + 2 * pages
    for n in range(pages):
        objects.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents {4 + 2 * n} 0 R "
                       f"/Resources << /Font << /F1 {font} 0 R >> >> >>".encode())
        drawing = f"0.2 0.4 0.8 rg 20 20 {width - 40} 60 re f BT /F1 18 Tf 20 {height - 40} Td (Page {n + 1}) Tj ET"
        objects.append(b"<< /Length %d >>\nstream\n%s\nendstream" % (len(drawing), drawing.encode()))
    objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


def zeros_deflated(size):
    """Raw deflate holding `size` zero bytes and nothing else, in about 13 bits for every 258 of them: one literal zero,
    then copies of the 258 bytes before, in one block of the fixed codes (as mm-server's tests/pdf_pages.rs builds it)."""
    out, held, count = bytearray(), 0, 0

    def put(value, bits):
        nonlocal held, count
        held |= value << count
        count += bits
        while count >= 8:
            out.append(held & 0xff)
            held >>= 8
            count -= 8

    def code(value, bits):
        # A Huffman code, which deflate packs from its most significant bit.
        put(int(format(value, f"0{bits}b")[::-1], 2), bits)

    put(1, 1)  # the last block
    put(1, 2)  # of the fixed codes
    code(0x30, 8)  # the literal 0
    written = 1
    while written + 258 <= size:
        code(0xc5, 8)  # a copy of 258 bytes (code 285)
        code(0, 5)  # from one byte back
        written += 258
    code(0, 7)  # the end of the block (code 256)
    if count:
        out.append(held & 0xff)
    return bytes(out)


def a_pdf_holding(unpacked):
    """A one-page PDF whose drawing is `unpacked` zero bytes, deflated: a few megabytes that stand for a gigabyte."""
    stream = zeros_deflated(unpacked)
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
               b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 260] /Contents 4 0 R >>",
               b"<< /Length %d /Filter /FlateDecode >>\nstream\n%s\nendstream" % (len(stream), stream)]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)
