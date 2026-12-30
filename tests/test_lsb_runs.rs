//! Adjacent little-endian `Lsb0` bit fields, which one read of a
//! little-endian integer serves where the cursor is at a byte boundary.
//! `seek_from_current = "0"` is the control: it keeps a field out of a run.
#![cfg(all(feature = "alloc", feature = "bits"))]

#[path = "test_common/requests.rs"]
pub mod requests;

use deku::no_std_io::{self, ErrorKind, Read, Seek, Write};
use deku::noseek::NoSeek;
use deku::prelude::*;

macro_rules! packed {
    ($name:ident, $($extra:tt)*) => {
        /// The unwind word of an ARM64 entry of a PE file, and a flag.
        #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "little", bit_order = "lsb")]
        struct $name {
            #[deku(bits = 2 $($extra)*)]
            flag: u8,
            #[deku(bits = 11 $($extra)*)]
            function_length: u16,
            #[deku(bits = 3 $($extra)*)]
            saved_float: u8,
            #[deku(bits = 4 $($extra)*)]
            saved_integer: u8,
            #[deku(bits = 1 $($extra)*)]
            homes: bool,
            #[deku(bits = 2 $($extra)*)]
            link: u8,
            #[deku(bits = 9 $($extra)*)]
            frame_size: u16,
        }
    };
}

packed!(Batched,);
packed!(Unbatched, , seek_from_current = "0");

fn wire(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

#[test]
fn a_run_reads_the_fields_its_own_reads_do() {
    for seed in 1..20_000u32 {
        let data = wire(4, seed);
        let (_, batched) = Batched::from_bytes((&data, 0)).unwrap();
        let (_, plain) = Unbatched::from_bytes((&data, 0)).unwrap();
        assert_eq!(
            (
                batched.flag,
                batched.function_length,
                batched.saved_float,
                batched.saved_integer,
                batched.homes,
                batched.link,
                batched.frame_size
            ),
            (
                plain.flag,
                plain.function_length,
                plain.saved_float,
                plain.saved_integer,
                plain.homes,
                plain.link,
                plain.frame_size
            ),
            "seed {seed}"
        );
        let word = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        assert_eq!(u32::from(batched.flag), word & 3, "seed {seed}");
        assert_eq!(
            u32::from(batched.function_length),
            word >> 2 & 0x7ff,
            "seed {seed}"
        );
        assert_eq!(u32::from(batched.frame_size), word >> 23, "seed {seed}");
        assert_eq!(batched.to_bytes().unwrap(), data, "seed {seed}");
    }
}

#[test]
fn a_run_cut_short_is_incomplete() {
    let data = wire(4, 5);
    for len in 0..4 {
        let read = Batched::from_bytes((&data[..len], 0));
        assert!(
            matches!(read, Err(DekuError::Incomplete(_))),
            "{len} bytes: {read:?}"
        );
    }
}

/// After four bits the cursor is off a byte boundary, so the run falls back
/// to its fields' own reads, which must give the same values.
#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
#[deku(endian = "little", bit_order = "lsb")]
struct AfterANibble {
    #[deku(bits = 4, seek_from_current = "0")]
    lead: u8,
    #[deku(bits = 6)]
    a: u8,
    #[deku(bits = 10)]
    b: u16,
    #[deku(bits = 4, seek_from_current = "0")]
    tail: u8,
}

#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
#[deku(endian = "little", bit_order = "lsb")]
struct AfterANibbleUnbatched {
    #[deku(bits = 4, seek_from_current = "0")]
    lead: u8,
    #[deku(bits = 6, seek_from_current = "0")]
    a: u8,
    #[deku(bits = 10, seek_from_current = "0")]
    b: u16,
    #[deku(bits = 4, seek_from_current = "0")]
    tail: u8,
}

#[test]
fn a_run_off_a_byte_boundary_reads_through_its_fields() {
    for seed in 1..5_000u32 {
        let data = wire(3, seed);
        let (_, batched) = AfterANibble::from_bytes((&data, 0)).unwrap();
        let (_, plain) = AfterANibbleUnbatched::from_bytes((&data, 0)).unwrap();
        assert_eq!(
            (batched.lead, batched.a, batched.b, batched.tail),
            (plain.lead, plain.a, plain.b, plain.tail),
            "seed {seed}"
        );
    }
}

/// Four uneven fields that together fill exactly three bytes.
#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
#[deku(endian = "little", bit_order = "lsb")]
struct Uneven {
    #[deku(bits = 5)]
    a: u8,
    #[deku(bits = 11)]
    b: u16,
    #[deku(bits = 3)]
    c: u8,
    #[deku(bits = 5)]
    d: u8,
}

#[test]
fn a_run_holds_whole_bytes() {
    for seed in 1..5_000u32 {
        let data = wire(3, seed);
        let bits = u32::from_le_bytes([data[0], data[1], data[2], 0]);
        let (_, read) = Uneven::from_bytes((&data, 0)).unwrap();
        assert_eq!(
            [
                u32::from(read.a),
                u32::from(read.b),
                u32::from(read.c),
                u32::from(read.d)
            ],
            [bits & 0x1f, bits >> 5 & 0x7ff, bits >> 16 & 7, bits >> 19],
            "seed {seed}"
        );
    }
}

#[test]
fn a_run_writes_the_bytes_its_fields_write_aligned_or_not() {
    for seed in 1..5_000u32 {
        let data = wire(3, seed);
        let (_, batched) = AfterANibble::from_bytes((&data, 0)).unwrap();
        let (_, plain) = AfterANibbleUnbatched::from_bytes((&data, 0)).unwrap();
        assert_eq!(
            batched.to_bytes().unwrap(),
            plain.to_bytes().unwrap(),
            "seed {seed}"
        );
        let (_, uneven) = Uneven::from_bytes((&data, 0)).unwrap();
        assert_eq!(uneven.to_bytes().unwrap(), data, "seed {seed}");
    }
}

#[test]
fn a_value_too_wide_for_its_bits_is_refused_as_outside_a_run() {
    let mut batched = Batched::from_bytes((&[0; 4], 0)).unwrap().1;
    let mut plain = Unbatched::from_bytes((&[0; 4], 0)).unwrap().1;
    batched.function_length = 0x800;
    plain.function_length = 0x800;
    let (batched, plain) = (batched.to_bytes(), plain.to_bytes());
    assert!(batched.is_err(), "{batched:?}");
    assert_eq!(format!("{batched:?}"), format!("{plain:?}"));
}

// A `u8` too wide for its bits is refused with the message of its own write.
#[test]
fn a_byte_too_wide_for_its_bits_is_refused_as_outside_a_run() {
    let mut batched = Batched::from_bytes((&[0; 4], 0)).unwrap().1;
    let mut plain = Unbatched::from_bytes((&[0; 4], 0)).unwrap().1;
    batched.flag = 4;
    plain.flag = 4;
    let (batched, plain) = (batched.to_bytes(), plain.to_bytes());
    assert!(batched.is_err(), "{batched:?}");
    assert_eq!(format!("{batched:?}"), format!("{plain:?}"));
}

#[test]
fn a_plain_integer_mid_byte_keeps_its_wire_format() {
    #[derive(DekuWrite)]
    #[deku(endian = "little", bit_order = "lsb")]
    struct Mixed {
        #[deku(bits = 4)]
        a: u8,
        b: u8,
        #[deku(bits = 4)]
        c: u8,
    }

    #[derive(DekuWrite)]
    #[deku(endian = "little", bit_order = "lsb")]
    struct Plain {
        #[deku(bits = 4)]
        a: u8,
        #[deku(seek_from_current = "0")]
        b: u8,
        #[deku(bits = 4)]
        c: u8,
    }

    let mixed = Mixed {
        a: 1,
        b: 0x23,
        c: 4,
    };
    let plain = Plain {
        a: 1,
        b: 0x23,
        c: 4,
    };
    let bytes = mixed.to_bytes().unwrap();
    assert_eq!(bytes, plain.to_bytes().unwrap());
    assert_eq!(bytes, [0x23, 0x14]);
}

#[derive(Debug, DekuRead, DekuWrite)]
#[deku(endian = "little", bit_order = "lsb")]
struct Pair {
    #[deku(bits = 8)]
    a: u8,
    #[deku(bits = 8)]
    b: u16,
}

#[derive(Debug, DekuRead, DekuWrite)]
#[deku(endian = "big")]
struct MsbPair {
    #[deku(bits = 8, assert_eq = "1")]
    a: u8,
    #[deku(bits = 8)]
    b: u16,
}

#[derive(Debug, DekuWrite)]
#[deku(endian = "big")]
struct MsbPartialRun {
    #[deku(bits = 8)]
    a: u8,
    #[deku(bits = 8)]
    b: u8,
    #[deku(bits = 4)]
    c: u8,
}

#[test]
fn a_late_width_error_preserves_earlier_writes_and_errors() {
    let pair = Pair { a: 1, b: 256 };
    assert_eq!(
        pair.to_slice(&mut []),
        Err(DekuError::Io(ErrorKind::WriteZero))
    );
    let mut buf = [0xee];
    assert!(matches!(
        pair.to_slice(&mut buf),
        Err(DekuError::InvalidParam(_))
    ));
    assert_eq!(buf, [1]);
}

struct ShortIo<T> {
    calls: usize,
    inner: T,
}

impl<T> ShortIo<T> {
    fn transfer(&mut self) -> no_std_io::Result<()> {
        self.calls += 1;
        match self.calls {
            2 => Err(ErrorKind::Interrupted.into()),
            3 => Err(ErrorKind::Other.into()),
            _ => Ok(()),
        }
    }
}

impl<T: Read> Read for ShortIo<T> {
    fn read(&mut self, buf: &mut [u8]) -> no_std_io::Result<usize> {
        self.transfer()?;
        self.inner.read(&mut buf[..1])
    }
}

#[test]
fn a_partial_read_counts_bytes_before_an_io_error() {
    let mut reader = Reader::new(NoSeek::new(ShortIo {
        calls: 0,
        inner: &[1, 2, 3][..],
    }));
    assert_eq!(
        Pair::from_reader_with_ctx(&mut reader, ()).unwrap_err(),
        DekuError::Io(ErrorKind::Other)
    );
    assert_eq!(reader.bits_read, 8);
    assert_eq!(reader.stream_position().unwrap(), 1);

    let next = Pair::from_reader_with_ctx(&mut reader, ()).unwrap();
    assert_eq!((next.a, next.b), (2, 3));
    assert_eq!(reader.bits_read, 24);
    assert_eq!(reader.stream_position().unwrap(), 3);
}

#[test]
fn a_partial_read_counts_bytes_before_eof() {
    let mut reader = Reader::new(NoSeek::new(&[1][..]));
    assert!(matches!(
        Pair::from_reader_with_ctx(&mut reader, ()),
        Err(DekuError::Incomplete(_))
    ));
    assert_eq!(reader.bits_read, 8);
    assert_eq!(reader.stream_position().unwrap(), 1);
}

#[test]
fn an_aligned_pair_is_read_in_one_request() {
    let pair = requests::assert_read_requests::<Pair>(&[1, 2], &[2]);
    assert_eq!((pair.a, pair.b), (1, 2));
}

#[test]
fn a_slice_cursor_counts_only_bytes_consumed_after_a_seek() {
    let mut cursor = no_std_io::Cursor::new(&[0, 1, 2][..]);
    let mut reader = Reader::from_slice_cursor(&mut cursor);
    reader.seek(no_std_io::SeekFrom::Start(2)).unwrap();
    assert!(matches!(
        Pair::from_reader_with_ctx(&mut reader, ()),
        Err(DekuError::Incomplete(_))
    ));
    assert_eq!(reader.bits_read, 24);
    assert_eq!(reader.stream_position().unwrap(), 3);
}

#[test]
fn a_partial_read_counts_bytes_after_replacing_the_slice() {
    let mut cursor = no_std_io::Cursor::new(&[1, 2][..]);
    let mut reader = Reader::from_slice_cursor(&mut cursor);
    *reader.as_mut().get_mut() = &[1];
    assert!(matches!(
        Pair::from_reader_with_ctx(&mut reader, ()),
        Err(DekuError::Incomplete(_))
    ));
    assert_eq!(reader.bits_read, 8);
    assert_eq!(reader.stream_position().unwrap(), 1);
}

impl<T: Write> Write for ShortIo<T> {
    fn write(&mut self, buf: &[u8]) -> no_std_io::Result<usize> {
        self.transfer()?;
        self.inner.write(&buf[..1])
    }

    fn flush(&mut self) -> no_std_io::Result<()> {
        self.inner.flush()
    }
}

#[test]
fn a_partial_write_counts_bytes_before_an_io_error() {
    let mut output = NoSeek::new(ShortIo {
        calls: 0,
        inner: Vec::new(),
    });
    let mut writer = Writer::new(&mut output);
    let pair = Pair { a: 1, b: 2 };
    assert_eq!(
        pair.to_writer(&mut writer, ()),
        Err(DekuError::Io(ErrorKind::Other))
    );
    assert_eq!(writer.bits_written, 8);
    assert_eq!(writer.stream_position().unwrap(), 1);

    Pair { a: 3, b: 4 }.to_writer(&mut writer, ()).unwrap();
    assert_eq!(writer.bits_written, 24);
    assert_eq!(writer.stream_position().unwrap(), 3);
    assert_eq!(output.get_ref().inner, [1, 3, 4]);
}

#[test]
fn a_partial_write_counts_bytes_before_write_zero() {
    let mut buf = [0xee];
    let mut writer = Writer::new(deku::writer::SliceWriter::new(&mut buf));
    let pair = Pair { a: 1, b: 2 };
    assert_eq!(
        pair.to_writer(&mut writer, ()),
        Err(DekuError::Io(ErrorKind::WriteZero))
    );
    assert_eq!(writer.bits_written, 8);
    assert_eq!(writer.stream_position().unwrap(), 1);
    assert_eq!(buf, [1]);
}

#[test]
fn an_msb0_partial_write_counts_bytes_before_an_io_error() {
    requests::assert_write_requests(&MsbPair { a: 1, b: 2 }, &[2]);
    let mut output = NoSeek::new(ShortIo {
        calls: 0,
        inner: Vec::new(),
    });
    let mut writer = Writer::new(&mut output);
    let pair = MsbPair { a: 1, b: 2 };
    assert_eq!(
        pair.to_writer(&mut writer, ()),
        Err(DekuError::Io(ErrorKind::Other))
    );
    assert_eq!(writer.bits_written, 8);
    assert_eq!(writer.stream_position().unwrap(), 1);

    MsbPair { a: 1, b: 4 }.to_writer(&mut writer, ()).unwrap();
    assert_eq!(writer.bits_written, 24);
    assert_eq!(writer.stream_position().unwrap(), 3);
    assert_eq!(output.get_ref().inner, [1, 1, 4]);
}

#[test]
fn an_msb0_non_byte_aligned_run_counts_bytes_before_write_zero() {
    let mut buf = [0xee];
    let mut writer = Writer::new(deku::writer::SliceWriter::new(&mut buf));
    let value = MsbPartialRun { a: 1, b: 2, c: 3 };
    assert_eq!(
        value.to_writer(&mut writer, ()),
        Err(DekuError::Io(ErrorKind::WriteZero))
    );
    assert_eq!(writer.bits_written, 8);
    assert_eq!(writer.stream_position().unwrap(), 1);
    assert_eq!(buf, [1]);
}

#[test]
fn an_aligned_pair_is_written_in_one_request() {
    requests::assert_write_requests(&Pair { a: 1, b: 2 }, &[2]);
}

/// The last seven bits must stay outside the two-byte run.
#[derive(Debug, DekuRead, DekuWrite)]
#[deku(endian = "little", bit_order = "lsb")]
struct Trimmed {
    #[deku(bits = 5)]
    a: u8,
    #[deku(bits = 11)]
    b: u16,
    #[deku(bits = 3)]
    c: u8,
    #[deku(bits = 4)]
    d: u8,
}

#[test]
fn a_run_leaves_a_partial_byte_to_the_trailing_fields() {
    let data = [0x21, 0, 0x5b];
    let value = requests::assert_read_requests::<Trimmed>(&data, &[2, 1]);
    assert_eq!((value.a, value.b, value.c, value.d), (1, 1, 3, 11));
    assert_eq!(value.to_bytes().unwrap(), data);
}
