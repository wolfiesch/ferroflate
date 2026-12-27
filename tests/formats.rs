//! Deflate streams inside the formats that carry them: PNG, ZIP, PDF, gzip and HTTP.
//!
//! The files in `formats/` come from other encoders. Each must decode to what flate2 reads, and end
//! exactly where its container says, although the decoder is given everything that follows. In the
//! other direction, containers filled by this crate are read back by flate2.
//!
//! - `image.png`: Pillow 10.2, with at most 128 bytes in an IDAT chunk.
//! - `book.xlsx`: a workbook packed by Info-ZIP 3.0 with `zip -X -fd`, so that local headers do not
//!   give any sizes.
//! - `page.pdf`: qpdf 12.4 with `--static-id --object-streams=generate --recompress-flate`.
//! - `log.gz`: a member from GNU gzip 1.12, then one from pigz 2.8.
//! - `gzip.http`, `deflate.http`: whole responses of a Node.js 22 server that flushes every event.
use ferroflate::inflate::{Error, Inflater};
use ferroflate::{gzip, Encoder, Flush};
use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use std::io::{Read, Write};

const PNG: &[u8] = include_bytes!("formats/image.png");
const XLSX: &[u8] = include_bytes!("formats/book.xlsx");
const PDF: &[u8] = include_bytes!("formats/page.pdf");
const LOG: &[u8] = include_bytes!("formats/log.gz");
const HTTP_GZIP: &[u8] = include_bytes!("formats/gzip.http");
const HTTP_DEFLATE: &[u8] = include_bytes!("formats/deflate.http");

/// The empty member at the end of every BGZF file, from the SAM specification.
const BGZF_END: &[u8] = b"\x1f\x8b\x08\x04\0\0\0\0\0\xff\x06\0BC\x02\0\x1b\0\x03\0\0\0\0\0\0\0\0\0";

const LEVELS: [u8; 6] = [0, 1, 2, 6, 9, 10];
/// Room for output in one call: a byte, less than a match, and more than any fixture needs.
const ROOMS: [usize; 3] = [1, 100, 100_000];

trait Decode {
    /// Returns whether the stream is complete, and how much was read and written.
    fn step(&mut self, input: &[u8], output: &mut [u8]) -> Result<(bool, usize, usize), Error>;
    fn has_more(&self) -> bool;
}

macro_rules! decode {
    ($($decoder:ty),*) => {$(
        impl Decode for $decoder {
            fn step(&mut self, input: &[u8], output: &mut [u8]) -> Result<(bool, usize, usize), Error> {
                let (read, written) = (self.total_in(), self.total_out());
                let done = self.decompress(input, output)?;
                let read = (self.total_in() - read) as usize;
                Ok((done, read, (self.total_out() - written) as usize))
            }
            fn has_more(&self) -> bool {
                self.can_read_without_input()
            }
        }
    )*};
}
decode!(Inflater, gzip::Decoder);

/// Decodes all that `input` allows. Returns whether the stream is complete, and how much of `input`
/// it took.
fn feed(
    decoder: &mut impl Decode,
    input: &[u8],
    room: usize,
    out: &mut Vec<u8>,
) -> Result<(bool, usize), Error> {
    let (mut at, mut buffer) = (0, vec![0; room]);
    loop {
        let (done, read, written) = decoder.step(&input[at..], &mut buffer)?;
        at += read;
        out.extend_from_slice(&buffer[..written]);
        if done || (at == input.len() && !decoder.has_more()) {
            return Ok((done, at));
        }
        assert!(read + written > 0, "stuck at {at} of {}", input.len());
    }
}

/// Compresses `data` with little room for output, and ends it with `flush`.
fn encode(encoder: &mut Encoder, mut data: &[u8], flush: Flush) -> Vec<u8> {
    let (mut out, mut buffer) = (Vec::new(), [0; 1_000]);
    loop {
        let p = encoder.compress(data, &mut buffer, flush);
        data = &data[p.consumed..];
        out.extend_from_slice(&buffer[..p.written]);
        if p.done || (flush != Flush::Finish && data.is_empty() && !encoder.has_pending_output()) {
            return out;
        }
        assert!(p.consumed + p.written > 0, "the stream stalled");
    }
}

/// What flate2 reads.
fn reference(mut decoder: impl Read) -> Vec<u8> {
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

/// Flips one bit of every byte in turn. `decode` returns the bytes it would accept, which can only
/// be the right ones: some bits, such as the padding of the last block, do not matter.
fn damage(stream: &[u8], expected: &[u8], decode: impl Fn(&[u8]) -> Option<Vec<u8>>) {
    assert!(decode(stream).unwrap() == expected);
    let mut bad = stream.to_vec();
    for at in 0..bad.len() {
        bad[at] ^= 1 << (at % 8);
        let accepted = decode(&bad);
        assert!(accepted.map_or(true, |out| out == expected), "byte {at}");
        bad[at] = stream[at];
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

fn le16(bytes: &[u8]) -> usize {
    u16::from_le_bytes(bytes[..2].try_into().unwrap()).into()
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().unwrap())
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|w| w == what)
}

/// A worksheet of more than one window.
fn sheet() -> Vec<u8> {
    let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>".to_vec();
    for n in 1..=2_000 {
        let square = n * n;
        write!(
            out,
            "<row r=\"{n}\"><c r=\"A{n}\"><v>{n}</v></c><c r=\"B{n}\"><v>{square}</v></c></row>"
        )
        .unwrap();
    }
    out.extend_from_slice(b"</sheetData></worksheet>");
    out
}

// PNG: one zlib stream, cut anywhere into the data of IDAT chunks.

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The type and data of every chunk. Their checksums must match.
fn chunks(png: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut rest = png.strip_prefix(SIGNATURE).unwrap();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (chunk, after) = rest[4..].split_at(4 + be32(rest) as usize);
        assert_eq!(be32(after), crc32(chunk));
        out.push(chunk.split_at(4));
        rest = &after[4..];
    }
    out
}

fn image_data(png: &[u8]) -> Vec<&[u8]> {
    let chunks = chunks(png).into_iter();
    chunks.filter(|c| c.0 == b"IDAT").map(|c| c.1).collect()
}

/// The fixture's image, compressed again and cut into chunks of 100 bytes.
fn write_png(level: u8) -> Vec<u8> {
    let lines = reference(ZlibDecoder::new(&image_data(PNG).concat()[..]));
    let stream = encode(&mut Encoder::new(true, level), &lines, Flush::Finish);
    let mut out = SIGNATURE.to_vec();
    let header = chunks(PNG)[0];
    let data = stream.chunks(100).map(|data| (&b"IDAT"[..], data));
    let end = (&b"IEND"[..], &b""[..]);
    for (kind, data) in [header].into_iter().chain(data).chain([end]) {
        let chunk = [kind, data].concat();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(&chunk);
        out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    }
    out
}

#[test]
fn png_image_data_is_one_stream_however_it_is_cut() {
    let parts = image_data(PNG);
    assert!(parts.len() > 1);
    let stream = parts.concat();
    let lines = reference(ZlibDecoder::new(&stream[..]));
    // 32 lines of a filter type and 48 pixels.
    assert_eq!(lines.len(), 32 * (1 + 48 * 3));

    let mut decoder = Inflater::new(true);
    let mut check = |parts: &[&[u8]], room: usize| {
        decoder.reset(true);
        let mut out = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let last = i == parts.len() - 1;
            // An empty chunk is valid, and is not the end of the image.
            assert_eq!(feed(&mut decoder, &[], room, &mut out), Ok((false, 0)));
            let fed = feed(&mut decoder, part, room, &mut out);
            assert_eq!(fed, Ok((last, part.len())));
        }
        assert!(out == lines);
    };
    for room in ROOMS {
        check(&parts, room);
        // The header and the checksum are cut too.
        for width in 1..=stream.len() {
            check(&stream.chunks(width).collect::<Vec<_>>(), room);
        }
    }
    damage(&stream, &lines, |bad| {
        let mut out = Vec::new();
        let fed = feed(&mut Inflater::new(true), bad, 100_000, &mut out);
        matches!(fed, Ok((true, _))).then_some(out)
    });
}

#[test]
fn png_files_read_back() {
    let lines = reference(ZlibDecoder::new(&image_data(PNG).concat()[..]));
    for level in LEVELS {
        let file = write_png(level);
        let parts = image_data(&file);
        assert!(parts.len() > 1);
        let back = reference(ZlibDecoder::new(&parts.concat()[..]));
        assert!(back == lines, "level {level}");
    }
}

// ZIP: raw deflate, checked by the CRC-32 and sizes of the central directory.

struct Entry<'a> {
    name: &'a [u8],
    crc: u32,
    packed: usize,
    size: usize,
    /// The entry's data and the rest of the archive.
    rest: &'a [u8],
}

fn entries(zip: &[u8]) -> Vec<Entry<'_>> {
    // Neither the fixture nor `write_xlsx` has an archive comment.
    let end = &zip[zip.len() - 22..];
    assert!(end.starts_with(b"PK\x05\x06"));
    let mut central = &zip[le32(&end[16..]) as usize..];
    let mut out = Vec::new();
    for _ in 0..le16(&end[10..]) {
        assert!(central.starts_with(b"PK\x01\x02"));
        assert_eq!(le16(&central[10..]), 8, "deflated");
        let local = &zip[le32(&central[42..]) as usize..];
        assert!(local.starts_with(b"PK\x03\x04"));
        let name = le16(&central[28..]);
        out.push(Entry {
            name: &central[46..46 + name],
            crc: le32(&central[16..]),
            packed: le32(&central[20..]) as usize,
            size: le32(&central[24..]) as usize,
            rest: &local[30 + le16(&local[26..]) + le16(&local[28..])..],
        });
        central = &central[46 + name + le16(&central[30..]) + le16(&central[32..])..];
    }
    out
}

/// The fixture with a longer worksheet, compressed again as a stream: the sizes follow the data.
fn write_xlsx(level: u8) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    let mut encoder = Encoder::new(false, level);
    let parts = entries(XLSX);
    for part in &parts {
        let data = match part.name.ends_with(b"sheet1.xml") {
            true => sheet(),
            false => reference(DeflateDecoder::new(&part.rest[..part.packed])),
        };
        encoder.reset();
        let packed = encode(&mut encoder, &data, Flush::Finish);
        let start = out.len() as u32;
        // Version 2.0, sizes after the data, deflate, midnight on January 1, 1980.
        let fixed = b"\x14\0\x08\0\x08\0\0\0\x21\0";
        let sums = [crc32(&data), packed.len() as u32, data.len() as u32].map(u32::to_le_bytes);
        let name = (part.name.len() as u32).to_le_bytes();
        out.extend([b"PK\x03\x04", &fixed[..], &[0; 12], &name, part.name].concat());
        out.extend([&packed, &b"PK\x07\x08"[..], &sums.concat()].concat());
        central.extend([b"PK\x01\x02\x14\0", &fixed[..], &sums.concat(), &name].concat());
        central.extend([&[0; 10], &start.to_le_bytes()[..], part.name].concat());
    }
    let start = out.len() as u32;
    let count = (parts.len() as u16).to_le_bytes();
    out.extend_from_slice(&central);
    out.extend([b"PK\x05\x06\0\0\0\0", &count[..], &count].concat());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[test]
fn xlsx_entries_end_where_the_archive_says() {
    let entries = entries(XLSX);
    assert_eq!(entries.len(), 5);
    let mut decoder = Inflater::new(false);
    for entry in &entries {
        let stream = &entry.rest[..entry.packed];
        let expected = reference(DeflateDecoder::new(stream));
        assert_eq!((crc32(&expected), expected.len()), (entry.crc, entry.size));
        for room in ROOMS {
            // A reader of a pipe does not know the size, and finds the descriptor after the end.
            decoder.reset(false);
            let mut out = Vec::new();
            let fed = feed(&mut decoder, entry.rest, room, &mut out);
            assert_eq!(fed, Ok((true, entry.packed)));
            assert!(out == expected);
            let descriptor = &entry.rest[entry.packed..];
            assert!(descriptor.starts_with(b"PK\x07\x08"));
            assert_eq!(le32(&descriptor[4..]), entry.crc);

            decoder.reset(false);
            out.clear();
            for (at, byte) in stream.chunks(1).enumerate() {
                let last = at == entry.packed - 1;
                let fed = feed(&mut decoder, byte, room, &mut out);
                assert_eq!(fed, Ok((last, 1)), "byte {at}");
            }
            assert!(out == expected);
        }
        damage(stream, &expected, |bad| {
            let mut out = Vec::new();
            let fed = feed(&mut Inflater::new(false), bad, 100_000, &mut out);
            (fed == Ok((true, entry.packed)) && crc32(&out) == entry.crc).then_some(out)
        });
    }
    let sheet = reference(DeflateDecoder::new(entries[4].rest));
    assert!(find(&sheet, b"<f>A20*A20</f><v>400</v>").is_some());
}

#[test]
fn xlsx_files_read_back() {
    for level in LEVELS {
        let file = write_xlsx(level);
        let (new, old) = (entries(&file), entries(XLSX));
        assert_eq!(new.len(), old.len());
        for (new, old) in new.iter().zip(&old) {
            assert_eq!(new.name, old.name);
            let back = reference(DeflateDecoder::new(&new.rest[..new.packed]));
            assert_eq!((crc32(&back), back.len()), (new.crc, new.size));
            if new.name.ends_with(b"sheet1.xml") {
                assert!(back == sheet(), "level {level}");
            } else {
                assert_eq!(new.crc, old.crc, "level {level}");
            }
        }
    }
}

// PDF: zlib in FlateDecode streams, whose dictionaries give the length.

/// The length of every stream, and its data with the rest of the file.
fn pdf_streams(pdf: &[u8]) -> Vec<(usize, &[u8])> {
    let mut rest = pdf;
    let mut out = Vec::new();
    while let Some(at) = find(rest, b"/Length ") {
        rest = &rest[at + 8..];
        let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
        let len = std::str::from_utf8(&rest[..digits]).unwrap();
        let len: usize = len.parse().unwrap();
        let start = find(rest, b"stream\n").unwrap() + 7;
        assert!(find(&rest[..start], b"/Filter /FlateDecode").is_some());
        rest = &rest[start..];
        out.push((len, rest));
        rest = &rest[len..];
        assert!(rest.starts_with(b"endstream") || rest.starts_with(b"\nendstream"));
    }
    out
}

fn page_text() -> Vec<u8> {
    let mut out = b"BT /F1 12 Tf 72 720 Td 14 TL\n".to_vec();
    for n in 1..=12 {
        writeln!(out, "(Line {n} of a compressed page) Tj T*").unwrap();
    }
    out.extend_from_slice(b"ET\n");
    out
}

/// A document of one page.
fn write_pdf(level: u8) -> Vec<u8> {
    let stream = ferroflate::zlib(&page_text(), level);
    let length = stream.len();
    let contents = format!("<< /Length {length} /Filter /FlateDecode >>\nstream\n");
    let objects: [&[u8]; 5] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
          /Resources << /Font << /F1 5 0 R >> >> >>",
        &[contents.as_bytes(), &stream, b"\nendstream"].concat(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ];
    let mut out = b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut table = "xref\n0 6\n0000000000 65535 f \n".to_string();
    for (i, object) in objects.into_iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        writeln!(out, "{} 0 obj", i + 1).unwrap();
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    writeln!(
        out,
        "{table}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    out
}

#[test]
fn pdf_streams_end_at_their_length() {
    // The objects, the page and the cross-reference table.
    let streams = pdf_streams(PDF);
    assert_eq!(streams.len(), 3);
    let mut decoder = Inflater::new(true);
    let mut contents = Vec::new();
    for (len, rest) in streams {
        let stream = &rest[..len];
        let expected = reference(ZlibDecoder::new(stream));
        for room in ROOMS {
            decoder.reset(true);
            let mut out = Vec::new();
            let fed = feed(&mut decoder, rest, room, &mut out);
            assert_eq!(fed, Ok((true, len)));
            assert!(out == expected);
        }
        damage(stream, &expected, |bad| {
            let mut out = Vec::new();
            let fed = feed(&mut Inflater::new(true), bad, 100_000, &mut out);
            (fed == Ok((true, len))).then_some(out)
        });
        contents.push(expected);
    }
    assert!(find(&contents[0], b"/Type /Catalog").is_some());
    assert!(contents[1] == page_text());
    // 8 lines of a predictor and 4 bytes.
    assert_eq!(contents[2].len(), 8 * 5);
}

#[test]
fn pdf_files_read_back() {
    for level in LEVELS {
        let file = write_pdf(level);
        let streams = pdf_streams(&file);
        assert_eq!(streams.len(), 1);
        let (len, rest) = streams[0];
        let back = reference(ZlibDecoder::new(&rest[..len]));
        assert!(back == page_text(), "level {level}");
    }
}

// gzip: members from any encoders, one after another.

struct Member {
    name: Option<Vec<u8>>,
    modified: u32,
    data: Vec<u8>,
}

/// Every member of a file that arrives in pieces, or `None` if it is cut short.
fn members(file: &[u8], width: usize, room: usize) -> Result<Option<Vec<Member>>, Error> {
    let mut decoder = gzip::Decoder::new();
    let (mut out, mut data) = (Vec::new(), Vec::new());
    for mut piece in file.chunks(width) {
        // The end of a member and the start of the next can share a piece.
        while !piece.is_empty() {
            let (done, read) = feed(&mut decoder, piece, room, &mut data)?;
            piece = &piece[read..];
            if done {
                out.push(Member {
                    name: decoder.name().map(<[u8]>::to_vec),
                    modified: decoder.modified(),
                    data: std::mem::take(&mut data),
                });
                decoder.reset();
            }
        }
    }
    Ok((decoder.total_in() == 0).then_some(out))
}

fn log(lines: std::ops::RangeInclusive<u32>, rest: &str) -> Vec<u8> {
    let lines = lines.map(|n| format!("{n:03} GET {rest}\n"));
    lines.collect::<String>().into_bytes()
}

/// Members of several sizes, one of them empty, from one encoder.
fn write_gzip(level: u8) -> Vec<u8> {
    let mut encoder = Encoder::gzip(level);
    let mut out = Vec::new();
    for data in [sheet(), Vec::new(), page_text()] {
        out.extend(encode(&mut encoder, &data, Flush::Finish));
        encoder.reset();
    }
    out
}

#[test]
fn gzip_members_of_different_encoders_follow_each_other() {
    let monday = log(1..=40, "/index.html 200");
    let tuesday = log(41..=80, "/about.html 404");
    let file = [LOG, BGZF_END].concat();
    let whole = [&monday[..], &tuesday].concat();
    assert!(reference(MultiGzDecoder::new(&file[..])) == whole);
    for room in ROOMS {
        for width in 1..=file.len() {
            let found = members(&file, width, room).unwrap().unwrap();
            assert_eq!(found.len(), 3, "pieces of {width}");
            let [first, second, last] = &found[..] else {
                unreachable!()
            };
            assert_eq!(first.name.as_deref(), Some(&b"monday.log"[..]));
            assert_eq!(second.name.as_deref(), Some(&b"tuesday.log"[..]));
            assert_eq!(last.name, None);
            assert_eq!([first, second].map(|m| m.modified), [1_577_934_246; 2]);
            assert!(first.data == monday && second.data == tuesday && last.data.is_empty());
        }
    }
    damage(&file, &whole, |bad| {
        let found = members(bad, bad.len(), 100_000).ok()??;
        Some(found.into_iter().flat_map(|m| m.data).collect())
    });
}

#[test]
fn gzip_members_read_back() {
    for level in LEVELS {
        let back = reference(MultiGzDecoder::new(&write_gzip(level)[..]));
        assert!(back == [sheet(), page_text()].concat(), "level {level}");
    }
}

// HTTP: gzip, or zlib under the name of deflate, in the chunks of a response.

/// The chunks of a response's body.
fn body(response: &[u8]) -> Vec<&[u8]> {
    let mut rest = &response[find(response, b"\r\n\r\n").unwrap() + 4..];
    let mut out = Vec::new();
    loop {
        let line = find(rest, b"\r\n").unwrap();
        let len = std::str::from_utf8(&rest[..line]).unwrap();
        let (chunk, after) = rest[line + 2..].split_at(usize::from_str_radix(len, 16).unwrap());
        rest = after.strip_prefix(b"\r\n").unwrap();
        if chunk.is_empty() {
            assert!(rest.is_empty());
            return out;
        }
        out.push(chunk);
    }
}

fn events() -> Vec<Vec<u8>> {
    let event = |n: usize| {
        let text = "tick tock ".repeat(n * 4);
        let text = text.trim_end();
        format!("data: {{\"event\": {n}, \"text\": \"{text}\"}}\n\n").into_bytes()
    };
    (1..=3).map(event).collect()
}

fn encoding(response: &[u8]) -> &'static str {
    match find(response, b"\r\nContent-Encoding: gzip\r\n") {
        Some(_) => "gzip",
        None => "deflate",
    }
}

/// A response that sends every event as soon as it is there.
fn write_http(encoding: &str, level: u8) -> Vec<u8> {
    let mut encoder = match encoding {
        "gzip" => Encoder::gzip(level),
        _ => Encoder::new(true, level),
    };
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: {encoding}\r\n\
         Connection: close\r\nTransfer-Encoding: chunked\r\n\r\n"
    )
    .into_bytes();
    let events = events().into_iter().map(|event| (event, Flush::Sync));
    for (event, flush) in events.chain([(Vec::new(), Flush::Finish)]) {
        let chunk = encode(&mut encoder, &event, flush);
        write!(out, "{:x}\r\n", chunk.len()).unwrap();
        out.extend([&chunk[..], b"\r\n"].concat());
    }
    out.extend_from_slice(b"0\r\n\r\n");
    out
}

fn check_response<D: Decode>(response: &[u8], new: impl Fn() -> D) {
    let chunks = body(response);
    let events = events();
    // The first chunk is the header, and the last one the end of the stream and the trailer.
    assert_eq!(chunks.len(), events.len() + 2);
    for room in ROOMS {
        let (mut decoder, mut out) = (new(), Vec::new());
        for (i, chunk) in chunks.iter().enumerate() {
            let fed = feed(&mut decoder, chunk, room, &mut out);
            assert_eq!(fed, Ok((i == chunks.len() - 1, chunk.len())));
            let sent = events[..i.min(events.len())].concat();
            assert!(out == sent, "chunk {i}, room {room}");
        }
    }
    let stream = chunks.concat();
    damage(&stream, &events.concat(), |bad| {
        let mut out = Vec::new();
        let fed = feed(&mut new(), bad, 100_000, &mut out);
        matches!(fed, Ok((true, _))).then_some(out)
    });
}

#[test]
fn http_events_can_be_read_when_their_chunk_arrives() {
    assert_eq!(encoding(HTTP_GZIP), "gzip");
    assert_eq!(encoding(HTTP_DEFLATE), "deflate");
    check_response(HTTP_GZIP, gzip::Decoder::new);
    check_response(HTTP_DEFLATE, || Inflater::new(true));
}

#[test]
fn http_events_can_be_read_when_their_chunk_is_sent() {
    fn check<W: Write>(chunks: &[&[u8]], mut decoder: W, sent: impl Fn(&W) -> &Vec<u8>) {
        let events = events();
        assert_eq!(chunks.len(), events.len() + 1);
        for (i, chunk) in chunks.iter().enumerate() {
            decoder.write_all(chunk).unwrap();
            decoder.flush().unwrap();
            let expected = events[..events.len().min(i + 1)].concat();
            assert!(*sent(&decoder) == expected, "chunk {i}");
        }
    }
    for level in LEVELS {
        let response = write_http("gzip", level);
        let chunks = body(&response);
        check(&chunks, flate2::write::GzDecoder::new(Vec::new()), |d| {
            d.get_ref()
        });
        let whole = reference(MultiGzDecoder::new(&chunks.concat()[..]));
        assert!(whole == events().concat());

        let response = write_http("deflate", level);
        let chunks = body(&response);
        check(&chunks, flate2::write::ZlibDecoder::new(Vec::new()), |d| {
            d.get_ref()
        });
        let whole = reference(ZlibDecoder::new(&chunks.concat()[..]));
        assert!(whole == events().concat());
    }
}

#[test]
fn http_deflate_without_a_zlib_header_can_be_retried() {
    // Some servers send raw deflate under this name. Clients then start again without the wrapper.
    let events = events().concat();
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), Default::default());
    encoder.write_all(&events).unwrap();
    let stream = encoder.finish().unwrap();
    let (mut decoder, mut out) = (Inflater::new(true), Vec::new());
    let fed = feed(&mut decoder, &stream, 100, &mut out);
    assert_eq!((fed, out.len()), (Err(Error::Malformed), 0));
    decoder.reset(false);
    let fed = feed(&mut decoder, &stream, 100, &mut out);
    assert_eq!(fed, Ok((true, stream.len())));
    assert!(out == events);
}
