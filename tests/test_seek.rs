#![cfg(feature = "std")]

use deku::{noseek::NoSeek, prelude::*};
use hexlit::hex;
use rstest::*;

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
pub struct Test {
    // how many following bytes to skip
    skip_u8: u8,
    #[deku(seek_from_current = "*skip_u8")]
    byte: u8,
    #[deku(seek_from_current = "0")]
    byte_after: u8,
    #[deku(seek_rewind)]
    byte_after_rewind: u8,
    #[deku(seek_from_start = "2")]
    byte_again: u8,
    #[deku(seek_from_end = "-1")]
    another: u8,
}

#[rstest(input, expected,
    case(&hex!("01002030"), Test{ skip_u8: 1, byte: 0x20, byte_after: 0x30, byte_after_rewind: 0x01, byte_again: 0x20, another: 0x30 }),
    case(&hex!("0200002030"), Test{ skip_u8: 2, byte: 0x20, byte_after: 0x30, byte_after_rewind: 0x02, byte_again: 0x00, another: 0x30 }),
    case(&hex!("00ffaa"), Test{ skip_u8: 0, byte: 0xff, byte_after: 0xaa, byte_after_rewind: 0x00, byte_again: 0xaa, another: 0xaa }),
)]
#[cfg(feature = "alloc")]
fn test_seek(input: &[u8], expected: Test) {
    let input = input.to_vec();
    let mut cursor = std::io::Cursor::new(input.clone());
    let (_, ret_read) = Test::from_reader((&mut cursor, 0)).unwrap();

    assert_eq!(ret_read, expected);

    let bytes = ret_read.to_bytes().unwrap();
    assert_eq!(bytes, input);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
#[deku(seek_from_current = "skip", ctx = "skip: usize")]
pub struct SeekCtxBefore {
    byte: u8,
}

#[rstest(input, ctx, expected,
    case(&hex!("0003"), 1, SeekCtxBefore{ byte: 0x03 }),
    case(&hex!("000004"), 2, SeekCtxBefore{ byte: 0x04 }),
)]
#[cfg(feature = "std")]
fn test_seek_ctx_before(input: &[u8], ctx: usize, expected: SeekCtxBefore) {
    use std::io::Cursor;
    let input = input.to_vec();

    let mut cursor = std::io::Cursor::new(input.clone());
    let mut reader = Reader::new(&mut cursor);
    let ret_read = SeekCtxBefore::from_reader_with_ctx(&mut reader, ctx).unwrap();

    assert_eq!(ret_read, expected);

    let mut buf = vec![];
    let mut cursor = Cursor::new(&mut buf);
    let mut writer = Writer::new(&mut cursor);
    ret_read.to_writer(&mut writer, ctx).unwrap();
    assert_eq!(buf, input);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
#[deku(seek_from_start = "1")]
pub struct SeekCtxBeforeStart {
    byte: u8,
}

#[rstest(input, expected,
    case(&hex!("0003"), SeekCtxBeforeStart{ byte: 0x03 }),
    case(&hex!("00ff"), SeekCtxBeforeStart{ byte: 0xff }),
)]
#[cfg(feature = "std")]
fn test_seek_ctx_start(input: &[u8], expected: SeekCtxBeforeStart) {
    use std::io::Cursor;
    let input = input.to_vec();

    let mut cursor = std::io::Cursor::new(input.clone());
    let mut reader = Reader::new(&mut cursor);
    let ret_read = SeekCtxBeforeStart::from_reader_with_ctx(&mut reader, ()).unwrap();

    assert_eq!(ret_read, expected);

    let mut buf = vec![];
    let mut cursor = Cursor::new(&mut buf);
    let mut writer = Writer::new(&mut cursor);
    ret_read.to_writer(&mut writer, ()).unwrap();
    assert_eq!(buf, input);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
#[deku(seek_from_end = "-2")]
pub struct SeekCtxBeforeEnd {
    byte: u8,
}

#[rstest(input, expected,
    case(&hex!("000300"), SeekCtxBeforeEnd{ byte: 0x03 }),
    case(&hex!("00ff00"), SeekCtxBeforeEnd{ byte: 0xff }),
)]
#[cfg(feature = "std")]
fn test_seek_ctx_end(input: &[u8], expected: SeekCtxBeforeEnd) {
    use std::io::Cursor;
    let input = input.to_vec();

    let mut cursor = std::io::Cursor::new(input.clone());
    let mut reader = Reader::new(&mut cursor);
    let ret_read = SeekCtxBeforeEnd::from_reader_with_ctx(&mut reader, ()).unwrap();

    assert_eq!(ret_read, expected);

    let mut buf = vec![0, 0, 0];
    let mut cursor = Cursor::new(&mut buf);
    let mut writer = Writer::new(&mut cursor);
    ret_read.to_writer(&mut writer, ()).unwrap();
    assert_eq!(buf, input);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
#[deku(seek_from_start = "0")]
pub struct SeekCtxNoSeek {
    byte: u8,
}

#[rstest(input, expected,
    case(&hex!("03"), SeekCtxNoSeek { byte: 0x03 }),
    case(&hex!("ff"), SeekCtxNoSeek { byte: 0xff }),
)]
#[cfg(feature = "std")]
fn test_seek_ctx_no_seek(input: &[u8], expected: SeekCtxNoSeek) {
    use std::io::Cursor;
    let input = input.to_vec();

    let mut cursor = std::io::Cursor::new(input.clone());
    let mut reader = Reader::new(&mut cursor);
    let ret_read = SeekCtxNoSeek::from_reader_with_ctx(&mut reader, ()).unwrap();

    assert_eq!(ret_read, expected);

    let mut buf = vec![];
    let mut cursor = Cursor::new(&mut buf);
    let mut writer = Writer::new(&mut cursor);
    ret_read.to_writer(&mut writer, ()).unwrap();
    assert_eq!(buf, input);

    let mut buf = vec![];
    let mut cursor = NoSeek::new(&mut buf);
    let mut writer = Writer::new(&mut cursor);
    ret_read.to_writer(&mut writer, ()).unwrap();
    assert_eq!(buf, input);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
pub struct SeekStartZero {
    #[deku(seek_from_current = "1")]
    tail: u8,
    #[deku(seek_from_start = "0")]
    head: u8,
}

#[test]
#[cfg(feature = "std")]
fn test_seek_from_start_zero_rewind() {
    let input = hex!("aabb");
    let expected = SeekStartZero {
        tail: 0xbb,
        head: 0xaa,
    };

    let (_, ret_read) = SeekStartZero::from_bytes((&input, 0)).unwrap();
    assert_eq!(ret_read, expected);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
pub struct SeekEndThenRewind {
    #[deku(seek_from_end = "-1")]
    tail: u8,
    #[deku(seek_from_start = "0")]
    head: u8,
}

#[test]
#[cfg(feature = "std")]
fn test_seek_from_end_rewind() {
    let input = hex!("aabb");
    let expected = SeekEndThenRewind {
        tail: 0xbb,
        head: 0xaa,
    };

    let (_, ret_read) = SeekEndThenRewind::from_bytes((&input, 0)).unwrap();
    assert_eq!(ret_read, expected);
}

#[derive(DekuRead, DekuWrite, Debug, PartialEq, Eq)]
pub struct SeekCurrentNegativeRewind {
    first: u8,
    second: u8,
    #[deku(seek_from_current = "-2")]
    first_again: u8,
}

#[test]
#[cfg(feature = "std")]
fn test_seek_from_current_negative_rewind() {
    let input = hex!("aabb");
    let expected = SeekCurrentNegativeRewind {
        first: 0xaa,
        second: 0xbb,
        first_again: 0xaa,
    };

    let (_, ret_read) = SeekCurrentNegativeRewind::from_bytes((&input, 0)).unwrap();
    assert_eq!(ret_read, expected);
}

#[test]
#[cfg(feature = "std")]
fn test_seek_error_preserves_bits_read() {
    use std::io::{Cursor, Seek, SeekFrom};
    let input = hex!("aabb").to_vec();
    let mut cursor = Cursor::new(input);
    let mut reader = Reader::new(&mut cursor);

    reader.seek(SeekFrom::Start(1)).unwrap();
    let bits_before = reader.bits_read;

    let result = reader.seek(SeekFrom::Current(-100));
    assert!(result.is_err());
    assert_eq!(reader.bits_read, bits_before);
}

#[cfg(feature = "bits")]
#[test]
fn test_seek_from_current_between_bits() {
    #[derive(DekuRead, DekuWrite, Debug, PartialEq)]
    struct Msb0 {
        #[deku(bits = 4)]
        first: u8,
        #[deku(bits = 4, seek_from_current = "1")]
        second: u8,
    }
    #[derive(DekuRead, DekuWrite, Debug, PartialEq)]
    #[deku(bit_order = "lsb")]
    struct Lsb0 {
        #[deku(bits = 4)]
        first: u8,
        #[deku(bits = 4, seek_from_current = "1")]
        second: u8,
    }

    let msb0 = Msb0 {
        first: 1,
        second: 4,
    };
    assert_eq!(Msb0::from_bytes((&hex!("1234"), 0)).unwrap().1, msb0);
    assert_eq!(msb0.to_bytes().unwrap(), hex!("1004"));

    let lsb0 = Lsb0 {
        first: 1,
        second: 4,
    };
    assert_eq!(Lsb0::from_bytes((&hex!("2143"), 0)).unwrap().1, lsb0);
    assert_eq!(lsb0.to_bytes().unwrap(), hex!("0140"));
}
