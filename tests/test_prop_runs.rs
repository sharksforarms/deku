//! Property tests: each type that a run, a byte run or a bulk read serves
//! must read and write what its twin does, whose fields keep their own reads.
//! `seek_from_current = "0"` keeps a field out of every run.
//!
//! ```text
//!  random field values, input bytes, bit offset, buffer length
//!                              |
//!               +--------------+--------------+
//!               v                             v
//!          fast type                      slow twin
//!      [a|b|c] one read             [a] [b] [c] one read
//!      for the whole run            for each field
//!               |                             |
//!               +--------------+--------------+
//!                              v
//!      read        the input bytes
//!      write       the random values, which often do not fit
//!      write back  the values that the input bytes hold
//!      round trip  the random values, where their write succeeds
//!                              |
//!                              v
//!            same value, same bytes and same error?
//! ```
//!
//! The twins of a `count`, a `read_all` and an enum id avoid the fast read in
//! another way, which the macro of each describes. `text`, `assert_same_write`
//! and `assert_same_read_but_short` give the differences that are allowed.
#![cfg(all(feature = "alloc", feature = "bits", not(miri)))]

use core::borrow::Borrow;

use bolero::{ValueGenerator, check, produce};
use deku::bitvec::{BitVec, Msb0};
use deku::ctx::{BitSize, Endian, Order};
use deku::no_std_io::Cursor;
#[cfg(feature = "std")]
use deku::noseek::NoSeek;
use deku::prelude::*;

/// Declares a struct with the fast reads and its twin without them, and a
/// constructor of each from a tuple of the field values.
macro_rules! twins {
    (
        #[deku($($top:tt)*)]
        struct $fast:ident / $slow:ident {
            $( #[deku($($attr:tt)*)] $field:ident : $ty:tt ),* $(,)?
        }
    ) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku($($top)*)]
        struct $fast { $( #[deku($($attr)*)] $field: $ty ),* }

        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku($($top)*)]
        struct $slow {
            $( #[deku(seek_from_current = "0")] #[deku($($attr)*)] $field: $ty ),*
        }

        impl $fast {
            #[allow(clippy::too_many_arguments)]
            fn new(($($field,)*): ($($ty,)*)) -> Self { Self { $($field),* } }
        }
        impl $slow {
            #[allow(clippy::too_many_arguments)]
            fn new(($($field,)*): ($($ty,)*)) -> Self { Self { $($field),* } }
        }
    };
}

/// The debug text of `value` with the twin's name made the same.
///
/// The size in `Incomplete` is left out: a run reports the bits of the
/// whole run, where a field reports its own.
fn text<T: core::fmt::Debug>(value: &T) -> String {
    // The run's overflow message drops "bit" from the field's own message.
    let text = format!("{value:?}")
        .replace("Slow", "Fast")
        .replace("larger than bit requested", "larger than requested");
    match text.find("Incomplete(NeedSize") {
        Some(at) => format!("{}Incomplete", &text[..at]),
        None => text,
    }
}

/// The value read after `offset` bits, and the bits read in total.
fn read_at<T, C>(data: &[u8], offset: usize, ctx: C) -> String
where
    T: for<'a> DekuReader<'a, C> + core::fmt::Debug,
{
    let mut cursor = Cursor::new(data);
    let mut reader = Reader::new(&mut cursor);
    if offset > 0 && u8::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(offset))).is_err()
    {
        return String::from("no room for the offset");
    }
    let value = T::from_reader_with_ctx(&mut reader, ctx);
    // Where a failed read leaves the reader is not part of its contract.
    if value.is_err() {
        return text(&value);
    }
    text(&(value, reader.bits_read))
}

/// The value read from a stream that cannot seek, and the bits read.
///
/// It needs `std`, because `NoSeek` panics on a seek without it.
#[cfg(feature = "std")]
fn read_unseekable<T>(data: &[u8]) -> String
where
    T: for<'a> DekuContainerRead<'a> + core::fmt::Debug,
{
    text(&T::from_reader((&mut NoSeek::new(data), 0)))
}

/// A stream that gives at most `step` bytes for each `read`, and that fails
/// where its bytes end if it is `broken`.
struct Pieces<'a> {
    inner: Cursor<&'a [u8]>,
    step: usize,
    broken: bool,
}

impl deku::no_std_io::Read for Pieces<'_> {
    fn read(&mut self, buf: &mut [u8]) -> deku::no_std_io::Result<usize> {
        let len = buf.len().min(self.step);
        let read = self.inner.read(&mut buf[..len])?;
        if read == 0 && len != 0 && self.broken {
            return Err(deku::no_std_io::ErrorKind::ConnectionReset.into());
        }
        Ok(read)
    }
}

impl deku::no_std_io::Seek for Pieces<'_> {
    fn seek(&mut self, pos: deku::no_std_io::SeekFrom) -> deku::no_std_io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// The value read after `offset` bits of `Pieces`, and the bits read.
fn read_pieces<T>(data: &[u8], offset: usize, step: usize, broken: bool) -> String
where
    T: for<'a> DekuReader<'a, ()> + core::fmt::Debug,
{
    let mut pieces = Pieces {
        inner: Cursor::new(data),
        step,
        broken,
    };
    let mut reader = Reader::new(&mut pieces);
    if offset > 0 && u8::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(offset))).is_err()
    {
        return String::from("no room for the offset");
    }
    let value = T::from_reader_with_ctx(&mut reader, ());
    if value.is_err() {
        return text(&value);
    }
    text(&(value, reader.bits_read))
}

/// The bytes written after `offset` zero bits, and the bits written.
fn write_at<T, C>(value: &T, offset: usize, ctx: C) -> String
where
    T: DekuWriter<C>,
{
    let mut out = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    if offset > 0 {
        0u8.to_writer(&mut writer, (Endian::Big, BitSize(offset)))
            .unwrap();
    }
    let result = value
        .to_writer(&mut writer, ctx)
        .and_then(|()| writer.finalize());
    // What a failed write leaves written is not part of its contract.
    if result.is_err() {
        return write_error(&result);
    }
    let bits = writer.bits_written;
    text(&(result, bits, out.into_inner()))
}

/// Asserts that twins agree on the write of the values that `data` holds.
/// Most random values do not fit their fields, so their writes fail. A value
/// that was read fits.
fn assert_same_write_back<F, S, C>(data: &[u8], offset: usize, ctx: C)
where
    F: for<'a> DekuReader<'a, C> + DekuWriter<C>,
    S: for<'a> DekuReader<'a, C> + DekuWriter<C>,
    C: Copy,
{
    let fast = value_at::<F, C>(data, offset, ctx);
    let slow = value_at::<S, C>(data, offset, ctx);
    if let (Some(fast), Some(slow)) = (fast, slow) {
        assert_same_write(write_at(&fast, offset, ctx), write_at(&slow, offset, ctx));
    }
}

/// The value that `data` holds after `offset` bits, if it reads.
fn value_at<T, C>(data: &[u8], offset: usize, ctx: C) -> Option<T>
where
    T: for<'a> DekuReader<'a, C>,
{
    let mut cursor = Cursor::new(data);
    let mut reader = Reader::new(&mut cursor);
    reader.skip_bits(offset, Order::Msb0).ok()?;
    T::from_reader_with_ctx(&mut reader, ctx).ok()
}

/// `from_bytes` at a bit offset, with what is left.
fn from_bytes<T>(data: &[u8], offset: usize) -> String
where
    T: for<'a> DekuContainerRead<'a> + core::fmt::Debug,
{
    text(&T::from_bytes((data, offset)).map(|((rest, off), v)| (rest.len(), off, v)))
}

/// The text of a failed write. A run checks each field before it writes any,
/// so where the output also runs out of room it can report the field first.
fn write_error<T: core::fmt::Debug>(result: &Result<T, DekuError>) -> String {
    match result {
        Err(DekuError::Io(_)) => String::from(OUT_OF_ROOM),
        _ => text(result),
    }
}

/// The text of a write that ran out of room.
const OUT_OF_ROOM: &str = "Err(Io)";

/// Asserts that two writes agree, where one that runs out of room agrees
/// with any failed write.
fn assert_same_write(fast: String, slow: String) {
    let failed = |text: &str| text.starts_with("Err(");
    if (fast == OUT_OF_ROOM && failed(&slow)) || (slow == OUT_OF_ROOM && failed(&fast)) {
        return;
    }
    assert_eq!(fast, slow);
}

/// `to_slice` into a buffer of `len` bytes, and the buffer after it.
fn to_slice<T: DekuContainerWrite>(value: &T, len: usize) -> String {
    let mut buf = vec![0xa5u8; len];
    let result = value.to_slice(&mut buf);
    if result.is_err() {
        return write_error(&result);
    }
    text(&(result, buf))
}

/// `to_bits`, which writes through a `BitVec`.
fn to_bits<T: DekuContainerWrite>(value: &T) -> String {
    text(
        &value
            .to_bits()
            .map(|bits: BitVec<u8, Msb0>| bits.iter().map(|b| *b).collect::<Vec<bool>>())
            .map_err(|_| ()),
    )
}

/// Asserts that two reads agree.
fn assert_same_read(fast: String, slow: String) {
    assert_eq!(fast, slow);
}

/// As `assert_same_read`, where a `bit_field` that can fail sits in a run.
/// The run reads all of its bits before the field, so on input too short for
/// the run it reports `Incomplete` where the field reports its own error.
/// The bit runs of deku 0.21 do the same.
fn assert_same_read_but_short(fast: String, slow: String) {
    let short = fast.starts_with("Err(Incomplete") || fast.starts_with("Err(Io(");
    if short && slow.starts_with("Err(") {
        return;
    }
    assert_same_read(fast, slow)
}

/// Asserts that each pair of twins agrees on every read and write.
macro_rules! assert_twins {
    ($fast:ty, $slow:ty, $tuple:expr, $data:expr, $offset:expr, $len:expr) => {
        assert_twins!($fast, $slow, $tuple, $data, $offset, $len, assert_same_read)
    };
    ($fast:ty, $slow:ty, $tuple:expr, $data:expr, $offset:expr, $len:expr, $same_read:ident) => {{
        let (tuple, data, offset, len) = ($tuple, $data, $offset, $len);
        $same_read(
            read_at::<$fast, ()>(&data, offset, ()),
            read_at::<$slow, ()>(&data, offset, ()),
        );
        $same_read(
            from_bytes::<$fast>(&data, offset),
            from_bytes::<$slow>(&data, offset),
        );
        for broken in [false, true] {
            let step = 1 + len % 4;
            $same_read(
                read_pieces::<$fast>(&data, offset, step, broken),
                read_pieces::<$slow>(&data, offset, step, broken),
            );
        }
        #[cfg(feature = "std")]
        $same_read(
            read_unseekable::<$fast>(&data),
            read_unseekable::<$slow>(&data),
        );
        let fast = <$fast>::new(tuple.clone());
        let slow = <$slow>::new(tuple);
        assert_same_write(write_at(&fast, offset, ()), write_at(&slow, offset, ()));
        assert_same_write(to_slice(&fast, len), to_slice(&slow, len));
        assert_eq!(
            fast.to_bytes().map_err(|e| text(&e)),
            slow.to_bytes().map_err(|e| text(&e))
        );
        assert_eq!(to_bits(&fast), to_bits(&slow));
        assert_same_write_back::<$fast, $slow, ()>(&data, offset, ());
        // What the fast type writes, it reads back as its twin does.
        if let (Ok(fast_bytes), Ok(slow_bytes)) = (fast.to_bytes(), slow.to_bytes()) {
            let back = <$fast>::from_bytes((&fast_bytes, 0)).map(|(_, v)| v);
            let slow_back = <$slow>::from_bytes((&slow_bytes, 0)).map(|(_, v)| v);
            assert_eq!(text(&back), text(&slow_back));
            if let Ok(back) = back {
                assert_eq!(back, fast);
            }
        }
    }};
}

twins! {
    #[deku(endian = "big")]
    struct BeFast / BeSlow {
        #[deku(bits = 3)] a: u8,
        #[deku(bits = 9, pad_bits_before = "2")] b: u16,
        #[deku(bits = 1)] c: bool,
        #[deku(bits = 17, pad_bits_after = "3")] d: u32,
        #[deku()] e: u8,
        #[deku(bits = 33)] f: u64,
        #[deku(bits = 7)] g: u8,
        #[deku(bits = 64)] h: u64,
        #[deku(bits = 1)] i: u8,
    }
}

twins! {
    #[deku(endian = "little", bit_order = "lsb")]
    struct LsbFast / LsbSlow {
        #[deku(bits = 3)] a: u8,
        #[deku(bits = 11)] b: u16,
        #[deku(bits = 1)] c: bool,
        #[deku(bits = 1)] d: u8,
        #[deku(bits = 32)] e: u32,
        #[deku(bits = 60)] f: u64,
        #[deku(bits = 4)] g: u8,
        #[deku()] h: u16,
        #[deku(bits = 5)] i: u8,
    }
}

twins! {
    #[deku(endian = "little")]
    struct LeMsbFast / LeMsbSlow {
        #[deku(bits = 11)] a: u16,
        #[deku(bits = 3)] b: u8,
        #[deku(bits = 18)] c: u32,
        #[deku(bits = 40)] d: u64,
        #[deku(bits = 64)] e: u64,
        #[deku(bits = 7)] f: u128,
        #[deku(bits = 1)] g: bool,
    }
}

twins! {
    #[deku(endian = "little")]
    struct LeBytesFast / LeBytesSlow {
        #[deku()] a: u16,
        #[deku()] b: i32,
        #[deku()] c: u8,
        #[deku()] d: i64,
        #[deku()] e: u128,
        #[deku()] f: i8,
        #[deku(endian = "big")] g: u32,
        #[deku(endian = "big")] h: i16,
        #[deku()] i: u64,
    }
}

twins! {
    #[deku()]
    struct DefaultBytesFast / DefaultBytesSlow {
        #[deku()] a: u16,
        #[deku()] b: u32,
        #[deku(endian = "little")] c: u16,
        #[deku(endian = "little")] d: i128,
        #[deku(bit_order = "msb")] e: u8,
        #[deku(bit_order = "msb")] f: u16,
    }
}

// Padding of 8 bits or more is skipped with a seek, which can pass the end of
// the input.
twins! {
    #[deku(endian = "big")]
    struct WidePadFast / WidePadSlow {
        #[deku(bits = 4)] a: u8,
        #[deku(bits = 4, pad_bits_after = "8")] b: u8,
        #[deku(bits = 3, pad_bits_before = "9")] c: u8,
        #[deku(bits = 4)] d: u8,
        #[deku(bits = 8)] e: u8,
        #[deku(bits = 8, pad_bits_after = "16")] f: u8,
    }
}

// The most padding that a run takes on each side of a field.
twins! {
    #[deku(endian = "big")]
    struct PadFast / PadSlow {
        #[deku(bits = 2, pad_bits_before = "7")] a: u8,
        #[deku(bits = 4, pad_bits_after = "7")] b: u8,
        #[deku(bits = 3, pad_bits_before = "7", pad_bits_after = "7")] c: u8,
        #[deku(bits = 2)] d: u8,
    }
}

// Each change of bit order leaves bits of the other order before a run.
twins! {
    #[deku(endian = "big")]
    struct MixedOrderFast / MixedOrderSlow {
        #[deku(bits = 3, bit_order = "lsb")] a: u8,
        #[deku(bits = 4)] b: u8,
        #[deku(bits = 6)] c: u8,
        #[deku(bits = 11)] d: u16,
        #[deku(bits = 5, bit_order = "lsb", endian = "little")] e: u8,
        #[deku(bits = 11, bit_order = "lsb", endian = "little")] f: u16,
        #[deku()] g: u16,
        #[deku()] h: u32,
        #[deku(bits = 5, bit_order = "lsb")] i: u8,
        #[deku()] j: u16,
        #[deku(endian = "little")] k: u16,
        #[deku(endian = "little")] l: u8,
        #[deku(bits = 3)] m: u8,
        #[deku(bits = 8)] n: u8,
    }
}

twins! {
    #[deku(endian = "big")]
    struct ArraysFast / ArraysSlow {
        #[deku()] a: [u8; 4],
        #[deku(bits = 3)] b: u8,
        #[deku()] c: [u8; 3],
        #[deku(bits = 5)] d: u8,
        #[deku()] e: u16,
        #[deku(bit_order = "msb")] f: [u8; 1],
    }
}

// A `bool` of more than one bit has values that fail to read.
twins! {
    #[deku(endian = "big")]
    struct WideBoolFast / WideBoolSlow {
        #[deku(bits = 6)] a: u8,
        #[deku(bits = 2)] b: bool,
        #[deku()] c: bool,
        #[deku(bits = 3)] d: bool,
        #[deku(bits = 5)] e: u8,
    }
}

/// The byte order that `seed` selects. An `endian` that calls this changes
/// after a field named `seed`, which hides the `ctx` of the same name.
fn endian_of<T: Borrow<u8>>(seed: T) -> Endian {
    if seed.borrow() % 2 == 0 {
        Endian::Little
    } else {
        Endian::Big
    }
}

/// As `endian_of`, for the bit order.
fn order_of<T: Borrow<u8>>(seed: T) -> Order {
    if seed.borrow() % 2 == 0 {
        Order::Lsb0
    } else {
        Order::Msb0
    }
}

/// Declares a struct whose `endian` depends on its first field, and its twin.
/// As with `asserted`, the field name must be in the macro itself.
macro_rules! endian_from_a_field {
    ($name:ident, $bit_order:literal $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "endian_of(seed)", bit_order = $bit_order, ctx = "seed: u8", ctx_default = "0")]
        struct $name {
            $(#[deku($extra = "0")])*
            seed: u8,
            $(#[deku($extra = "0")])*
            a: u16,
            $(#[deku($extra = "0")])*
            b: u32,
            $(#[deku($extra = "0")])*
            c: u8,
        }
        impl $name {
            fn new((seed, a, b, c): (u8, u16, u32, u8)) -> Self {
                Self { seed, a, b, c }
            }
        }
    };
}

endian_from_a_field!(EndianExprFast, "msb");
endian_from_a_field!(EndianExprSlow, "msb", seek_from_current);
endian_from_a_field!(LsbEndianExprFast, "lsb");
endian_from_a_field!(LsbEndianExprSlow, "lsb", seek_from_current);

/// As `endian_from_a_field`, for `bit_order`.
macro_rules! order_from_a_field {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "little", bit_order = "order_of(seed)", ctx = "seed: u8", ctx_default = "0")]
        struct $name {
            $(#[deku($extra = "0")])*
            seed: u8,
            #[deku(bits = 4 $(, $extra = "0")*)]
            a: u8,
            #[deku(bits = 12 $(, $extra = "0")*)]
            b: u16,
            $(#[deku($extra = "0")])*
            c: u8,
        }
        impl $name {
            fn new((seed, a, b, c): (u8, u8, u16, u8)) -> Self {
                Self { seed, a, b, c }
            }
        }
    };
}

order_from_a_field!(OrderExprFast);
order_from_a_field!(OrderExprSlow, seek_from_current);

/// Declares a struct whose fields carry assertions, and its twin. A macro
/// cannot take the assertions as input: the field names in them would not
/// resolve.
macro_rules! asserted {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "big")]
        struct $name {
            #[deku(bits = 4, assert = "*a < 10" $(, $extra = "0")*)]
            a: u8,
            #[deku(bits = 4 $(, $extra = "0")*)]
            b: u8,
            #[deku(assert = "*c % 2 == 0" $(, $extra = "0")*)]
            c: u16,
            #[deku(assert_eq = "0x12" $(, $extra = "0")*)]
            d: u8,
            #[deku(bits = 12 $(, $extra = "0")*)]
            e: u16,
            #[deku(bits = 4, assert = "*f != 0" $(, $extra = "0")*)]
            f: u8,
        }
        impl $name {
            fn new((a, b, c, d, e, f): (u8, u8, u16, u8, u16, u8)) -> Self {
                Self { a, b, c, d, e, f }
            }
        }
    };
}

asserted!(AssertFast);
asserted!(AssertSlow, seek_from_current);

/// As `asserted`, for a little-endian `Lsb0` run.
macro_rules! lsb_asserted {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "little", bit_order = "lsb")]
        struct $name {
            #[deku(bits = 4, assert = "*a < 10" $(, $extra = "0")*)]
            a: u8,
            #[deku(bits = 12 $(, $extra = "0")*)]
            b: u16,
            #[deku(bits = 8, assert_eq = "0x34" $(, $extra = "0")*)]
            c: u8,
            #[deku(bits = 8, assert = "*d != *a" $(, $extra = "0")*)]
            d: u8,
        }
        impl $name {
            fn new((a, b, c, d): (u8, u16, u8, u8)) -> Self {
                Self { a, b, c, d }
            }
        }
    };
}

lsb_asserted!(LsbAssertFast);
lsb_asserted!(LsbAssertSlow, seek_from_current);

/// As `asserted`, for counts of primitives. `seek_from_current` does not keep
/// a count out of the bulk read, and a `ctx` does: the twin gives each
/// element its endian as a `ctx`.
macro_rules! counted {
    ($name:ident, $little:meta, $big:meta) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        struct $name {
            n: u8,
            #[deku(count = "n")]
            #[$little]
            a: Vec<u16>,
            #[deku(count = "n")]
            #[$big]
            b: Vec<i32>,
            #[deku(count = "n")]
            #[$little]
            c: Vec<u64>,
            #[deku(count = "*n as usize * 40")]
            #[$big]
            d: Vec<u16>,
            #[deku(count = "n")]
            #[$little]
            e: Vec<f32>,
            #[deku(count = "n")]
            #[$big]
            f: Vec<i8>,
        }
        impl $name {
            #[allow(clippy::type_complexity)]
            fn new(
                (n, a, b, c, d, e, f): (
                    u8,
                    Vec<u16>,
                    Vec<i32>,
                    Vec<u64>,
                    Vec<u16>,
                    Vec<f32>,
                    Vec<i8>,
                ),
            ) -> Self {
                Self {
                    n,
                    a,
                    b,
                    c,
                    d,
                    e,
                    f,
                }
            }
        }
    };
}

counted!(CountFast, deku(endian = "little"), deku(endian = "big"));
counted!(
    CountSlow,
    deku(ctx = "deku::ctx::Endian::Little"),
    deku(ctx = "deku::ctx::Endian::Big")
);

/// One byte of a `read_all`, in a type of its own, so that the twin reads
/// each byte with its own read.
#[derive(Clone, PartialEq, DekuRead, DekuWrite)]
struct Byte(u8);

impl core::fmt::Debug for Byte {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(f)
    }
}

/// A `read_all` of bytes after a byte of bit fields, and its twin.
macro_rules! read_all {
    ($name:ident, $byte:ident, $from:expr) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        struct $name {
            #[deku(bits = 3, endian = "big")]
            n: u8,
            #[deku(bits = 5, endian = "big")]
            m: u8,
            #[deku(read_all)]
            rest: Vec<$byte>,
        }
        impl $name {
            fn new((n, m, rest): (u8, u8, Vec<u8>)) -> Self {
                Self {
                    n,
                    m,
                    rest: rest.into_iter().map($from).collect(),
                }
            }
        }
    };
}

read_all!(ReadAllFast, u8, |b| b);
read_all!(ReadAllSlow, Byte, Byte);

/// An enum whose id and variants are bits of a run, and its twin, which
/// reads its id of a width given as an expression and each field on its own.
macro_rules! instruction {
    ($name:ident, $bits:tt $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(id_type = "u8", bits = $bits, endian = "big")]
        enum $name {
            #[deku(id = 0)]
            A(#[deku(bits = 5 $(, $extra = "0")*)] u8),
            #[deku(id = 1)]
            B {
                #[deku(bits = 13 $(, $extra = "0")*)]
                x: u16,
            },
            #[deku(id = 2)]
            C(#[deku($($extra = "0")*)] u8),
            #[deku(id_pat = "3..=4")]
            D(u8, #[deku(bits = 5 $(, $extra = "0")*)] u8),
            #[deku(id = 5)]
            E {
                #[deku(bits = 1 $(, $extra = "0")*)]
                a: bool,
                #[deku(bits = 50 $(, $extra = "0")*)]
                b: u64,
                #[deku(bits = 4 $(, $extra = "0")*)]
                c: u8,
            },
            #[deku(id = 7)]
            G(#[deku(bits = 3 $(, $extra = "0")*)] u8),
            #[deku(id = 6)]
            F(
                #[deku(bits = 2, pad_bits_before = "3" $(, $extra = "0")*)] u8,
                #[deku(bits = 7 $(, $extra = "0")*)] u16,
            ),
        }
        impl $name {
            fn new((which, a, b, c, d): (u8, u8, u16, u64, bool)) -> Self {
                match which % 7 {
                    0 => Self::A(a),
                    1 => Self::B { x: b },
                    2 => Self::C(a),
                    3 => Self::D(3 + a % 2, b as u8),
                    4 => Self::E { a: d, b: c, c: a },
                    5 => Self::F(a, b),
                    _ => Self::G(a),
                }
            }
        }
    };
}

instruction!(EnumFast, 3);
instruction!(EnumSlow, "2 + 1", seek_from_current);

/// A flag that joins a run as a `bit_field`.
#[derive(Copy, Clone, Debug, PartialEq, DekuRead, DekuWrite, DekuBitField)]
#[deku(id_type = "u8", bits = 1, endian = "big", ctx = "_: deku::ctx::Endian")]
enum Flag {
    #[deku(id = 0)]
    Off,
    #[deku(id = 1)]
    On,
}

/// Two fields that join a run as a `bit_field`.
#[derive(Copy, Clone, Debug, PartialEq, DekuRead, DekuWrite, DekuBitField)]
#[deku(endian = "big", ctx = "_: deku::ctx::Endian")]
struct Split {
    #[deku(bits = 3)]
    low: u8,
    #[deku(bits = 5, pad_bits_after = "1")]
    high: u8,
}

/// A 2-bit id with ids that no variant has, as a `bit_field`.
#[derive(Copy, Clone, Debug, PartialEq, DekuRead, DekuWrite, DekuBitField)]
#[deku(id_type = "u8", bits = 2, endian = "big", ctx = "_: deku::ctx::Endian")]
enum Shape {
    #[deku(id = 0)]
    Dot(#[deku(bits = 9)] u16),
    #[deku(id = 1)]
    Line(#[deku(bits = 4, pad_bits_after = "5")] u8),
    #[deku(id = 2)]
    Pair(#[deku(bit_field)] Split),
}

/// `bit_field` types in a run, and the twin.
macro_rules! with_bit_fields {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "big")]
        struct $name {
            #[deku(bit_field $(, $extra = "0")*)]
            flag: Flag,
            #[deku(bits = 4 $(, $extra = "0")*)]
            a: u8,
            #[deku(bit_field, pad_bits_before = "2" $(, $extra = "0")*)]
            split: Split,
            #[deku(bit_field $(, $extra = "0")*)]
            shape: Shape,
            #[deku(bits = 9 $(, $extra = "0")*)]
            b: u16,
            #[deku(bit_field $(, $extra = "0")*)]
            last: Flag,
        }
        impl $name {
            fn new((f, a, low, high, s, b, l): (bool, u8, u8, u8, u8, u16, bool)) -> Self {
                let flag = |on| if on { Flag::On } else { Flag::Off };
                let split = Split { low, high };
                let shape = match s % 3 {
                    0 => Shape::Dot(b),
                    1 => Shape::Line(a),
                    _ => Shape::Pair(split),
                };
                Self { flag: flag(f), a, split, shape, b, last: flag(l) }
            }
        }
    };
}

with_bit_fields!(BitFieldFast);
with_bit_fields!(BitFieldSlow, seek_from_current);

/// A run whose endian and bit order come from a `ctx`, and the twin.
macro_rules! from_ctx {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(
            endian = "endian",
            bit_order = "order",
            ctx = "endian: deku::ctx::Endian, order: deku::ctx::Order"
        )]
        struct $name {
            #[deku(bits = 3 $(, $extra = "0")*)]
            a: u8,
            #[deku(bits = 13 $(, $extra = "0")*)]
            b: u16,
            #[deku(bits = 1 $(, $extra = "0")*)]
            c: bool,
            #[deku(bits = 7 $(, $extra = "0")*)]
            d: u8,
            #[deku(bits = 40 $(, $extra = "0")*)]
            e: u64,
            #[deku(bits = 3 $(, $extra = "0")*)]
            f: u8,
        }
        impl $name {
            fn new((a, b, c, d, e, f): (u8, u16, bool, u8, u64, u8)) -> Self {
                Self { a, b, c, d, e, f }
            }
        }
    };
}

from_ctx!(CtxFast);
from_ctx!(CtxSlow, seek_from_current);

/// A byte run whose endian comes from a `ctx`, and the twin.
macro_rules! bytes_from_ctx {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "endian", ctx = "endian: deku::ctx::Endian")]
        struct $name {
            $(#[deku($extra = "0")])*
            a: u16,
            $(#[deku($extra = "0")])*
            b: i32,
            $(#[deku($extra = "0")])*
            c: u128,
        }
        impl $name {
            fn new((a, b, c): (u16, i32, u128)) -> Self {
                Self { a, b, c }
            }
        }
    };
}

bytes_from_ctx!(CtxBytesFast);
bytes_from_ctx!(CtxBytesSlow, seek_from_current);

/// As `instruction`, with an id wider than a byte and a pattern of each kind.
macro_rules! wide_id {
    ($name:ident, $bits:tt $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(id_type = "u16", bits = $bits, endian = "big")]
        enum $name {
            #[deku(id = 0)]
            A(#[deku(bits = 6 $(, $extra = "0")*)] u8),
            #[deku(id_pat = "1 | 3")]
            B(u16, #[deku(bits = 14 $(, $extra = "0")*)] u16),
            #[deku(id_pat = "4..512")]
            C(
                u16,
                #[deku(bits = 1 $(, $extra = "0")*)] bool,
                #[deku(bits = 21 $(, $extra = "0")*)] u32,
            ),
            #[deku(id_pat = "_")]
            D(u16, #[deku(bits = 54 $(, $extra = "0")*)] u64),
        }
        impl $name {
            fn new((which, id, a, b, c): (u8, u16, u8, bool, u64)) -> Self {
                match which % 4 {
                    0 => Self::A(a),
                    1 => Self::B(1 + (id & 2), id),
                    2 => Self::C(4 + id % 508, b, c as u32),
                    _ => Self::D(512 + id % 512, c),
                }
            }
        }
    };
}

wide_id!(WideIdFast, 10);
wide_id!(WideIdSlow, "5 + 5", seek_from_current);

/// A `bit_field` that fills the widest run.
#[derive(Copy, Clone, Debug, PartialEq, DekuRead, DekuWrite, DekuBitField)]
#[deku(endian = "big", ctx = "_: deku::ctx::Endian")]
struct Full(#[deku(bits = 64)] u64);

/// A `bit_field` of whole bytes.
#[derive(Copy, Clone, Debug, PartialEq, DekuRead, DekuWrite, DekuBitField)]
#[deku(endian = "big", ctx = "_: deku::ctx::Endian")]
struct Whole(#[deku(bits = 3)] u8, #[deku(bits = 5)] u8);

/// Runs of only `bit_field` types: whole bytes, too wide, and packed.
macro_rules! only_bit_fields {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "big")]
        struct $name {
            #[deku(bit_field $(, $extra = "0")*)]
            a: Whole,
            #[deku(bit_field $(, $extra = "0")*)]
            b: Whole,
            #[deku(assert = "true")]
            split: u8,
            #[deku(bit_field $(, $extra = "0")*)]
            c: Full,
            #[deku(bit_field $(, $extra = "0")*)]
            d: Flag,
            #[deku(assert = "true")]
            again: u8,
            #[deku(bit_field $(, $extra = "0")*)]
            e: Flag,
            #[deku(bit_field $(, $extra = "0")*)]
            f: Whole,
        }
        impl $name {
            fn new((a, b, split, c, d, again): (u8, u8, u8, u64, bool, u8)) -> Self {
                let flag = if d { Flag::On } else { Flag::Off };
                Self {
                    a: Whole(a, b),
                    b: Whole(b, a),
                    split,
                    c: Full(c),
                    d: flag,
                    again,
                    e: flag,
                    f: Whole(a, a),
                }
            }
        }
    };
}

only_bit_fields!(OnlyBitFieldsFast);
only_bit_fields!(OnlyBitFieldsSlow, seek_from_current);

/// Runs beside fields of a type parameter, one of them a `bit_field`.
macro_rules! generic {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "big")]
        struct $name<T, B>
        where
            T: DekuWriter<Endian> + for<'a> DekuReader<'a, Endian>,
            B: DekuBitField + DekuWriter<Endian> + for<'a> DekuReader<'a, Endian>,
        {
            #[deku(bits = 3 $(, $extra = "0")*)]
            a: u8,
            #[deku(bit_field $(, $extra = "0")*)]
            b: B,
            #[deku(bits = 4 $(, $extra = "0")*)]
            c: u8,
            $(#[deku($extra = "0")])*
            d: T,
            $(#[deku($extra = "0")])*
            e: u16,
            $(#[deku($extra = "0")])*
            f: u32,
            #[deku(bits = 5, bit_order = "lsb", endian = "little" $(, $extra = "0")*)]
            g: u8,
            #[deku(bits = 11, bit_order = "lsb", endian = "little" $(, $extra = "0")*)]
            h: u16,
        }
        impl<T, B> $name<T, B>
        where
            T: DekuWriter<Endian> + for<'a> DekuReader<'a, Endian>,
            B: DekuBitField + DekuWriter<Endian> + for<'a> DekuReader<'a, Endian>,
        {
            #[allow(clippy::type_complexity)]
            fn new((a, b, c, d, e, f, g, h): (u8, B, u8, T, u16, u32, u8, u16)) -> Self {
                Self { a, b, c, d, e, f, g, h }
            }
        }
    };
}

generic!(GenericFast);
generic!(GenericSlow, seek_from_current);

/// As `wide_id`, for an id type and width of its own.
macro_rules! id_of_type {
    ($name:ident, $id:tt, $typ:ty, $bits:tt $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(id_type = $id, bits = $bits, endian = "big")]
        enum $name {
            #[deku(id = 0)]
            A(#[deku(bits = 3 $(, $extra = "0")*)] u8),
            #[deku(id_pat = "1..=9")]
            B(
                $typ,
                #[deku(bits = 1 $(, $extra = "0")*)] bool,
                #[deku(bits = 3 $(, $extra = "0")*)] u8,
            ),
            #[deku(id_pat = "_")]
            C($typ, #[deku(bits = 4 $(, $extra = "0")*)] u8),
        }
        impl $name {
            fn new((which, id, a, b): (u8, $typ, u8, bool)) -> Self {
                match which % 3 {
                    0 => Self::A(a),
                    1 => Self::B(1 + id % 9, b, a),
                    _ => Self::C(id, a),
                }
            }
        }
    };
}

id_of_type!(Id32Fast, "u32", u32, 12);
id_of_type!(Id32Slow, "u32", u32, "10 + 2", seek_from_current);
id_of_type!(Id32FullFast, "u32", u32, 32);
id_of_type!(Id32FullSlow, "u32", u32, "30 + 2", seek_from_current);
id_of_type!(Id64Fast, "u64", u64, 13);
id_of_type!(Id64Slow, "u64", u64, "10 + 3", seek_from_current);
id_of_type!(Id64WideFast, "u64", u64, 59);
id_of_type!(Id64WideSlow, "u64", u64, "50 + 9", seek_from_current);

/// A reader that counts the calls of `read`.
struct Counting<'a> {
    inner: Cursor<&'a [u8]>,
    reads: usize,
}

impl deku::no_std_io::Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> deku::no_std_io::Result<usize> {
        self.reads += 1;
        self.inner.read(buf)
    }
}

impl deku::no_std_io::Seek for Counting<'_> {
    fn seek(&mut self, pos: deku::no_std_io::SeekFrom) -> deku::no_std_io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// The calls of `read` that a read of `T` makes.
fn reads_of<T: for<'a> DekuReader<'a, ()>>(data: &[u8]) -> usize {
    let mut counting = Counting {
        inner: Cursor::new(data),
        reads: 0,
    };
    let mut reader = Reader::new(&mut counting);
    T::from_reader_with_ctx(&mut reader, ()).unwrap();
    counting.reads
}

/// Each fast type makes fewer reads than its twin, so that the properties
/// below test the fast reads and not two copies of the slow ones. A big-endian
/// bit run reads one byte at a time, as its fields do, so it is not here.
#[test]
fn fast_types_take_the_fast_reads() {
    let mut data = vec![0u8; 8192];
    data[0] = 0x3f;
    data[1] = 0x12;
    data[2] = 0x34;
    data[3] = 0x12;
    data[4] = 0x34;
    data[5] = 0x01;
    let pairs = [
        (
            "Lsb",
            reads_of::<LsbFast>(&data),
            reads_of::<LsbSlow>(&data),
        ),
        (
            "LeBytes",
            reads_of::<LeBytesFast>(&data),
            reads_of::<LeBytesSlow>(&data),
        ),
        (
            "DefaultBytes",
            reads_of::<DefaultBytesFast>(&data),
            reads_of::<DefaultBytesSlow>(&data),
        ),
        (
            "Count",
            reads_of::<CountFast>(&data),
            reads_of::<CountSlow>(&data),
        ),
        (
            "ReadAll",
            reads_of::<ReadAllFast>(&data),
            reads_of::<ReadAllSlow>(&data),
        ),
    ];
    // A big-endian bit run reads one byte at a time, so the fused enum shows
    // in the bits it asks for where the input is short.
    assert_eq!(
        EnumFast::from_bytes((&[0x20], 0)).err(),
        Some(DekuError::Incomplete(NeedSize::new(10))),
    );
    assert_eq!(
        EnumSlow::from_bytes((&[0x20], 0)).err(),
        Some(DekuError::Incomplete(NeedSize::new(13))),
    );
    for (name, fast, slow) in pairs {
        println!("{name}: {fast} reads, twin {slow}");
        assert!(fast < slow, "{name}: {fast} reads, twin {slow}");
    }
}

/// Random input bytes, fewer than `max` of them.
fn bytes(max: usize) -> impl ValueGenerator<Output = Vec<u8>> {
    produce::<Vec<u8>>().with().len(0..max)
}

// Each property runs for one second, or for the iterations that it sets.
// `BOLERO_RANDOM_ITERATIONS` or `BOLERO_RANDOM_TEST_TIME_MS` sets the time.
// A failure prints its shrunk input and the `BOLERO_RANDOM_SEED` that finds
// it again.

#[test]
fn be_msb0_runs() {
    check!()
        .with_generator((
            produce::<(u8, u16, bool, u32, u8, u64, u8, u64, u8)>(),
            bytes(32),
            0usize..8,
            0usize..32,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(BeFast, BeSlow, tuple, data, offset, len);
        });
}

#[test]
fn le_lsb0_runs() {
    check!()
        .with_generator((
            produce::<(u8, u16, bool, u8, u32, u64, u8, u16, u8)>(),
            bytes(32),
            0usize..8,
            0usize..32,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(LsbFast, LsbSlow, tuple, data, offset, len);
        });
}

#[test]
fn le_msb0_fields() {
    check!()
        .with_generator((
            produce::<(u16, u8, u32, u64, u64, u128, bool)>(),
            bytes(32),
            0usize..8,
            0usize..32,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(LeMsbFast, LeMsbSlow, tuple, data, offset, len);
        });
}

#[test]
fn little_endian_byte_runs() {
    check!()
        .with_generator((
            produce::<(u16, i32, u8, i64, u128, i8, u32, i16, u64)>(),
            bytes(64),
            0usize..8,
            0usize..64,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(LeBytesFast, LeBytesSlow, tuple, data, offset, len);
        });
}

#[test]
fn default_endian_byte_runs() {
    check!()
        .with_generator((
            produce::<(u16, u32, u16, i128, u8, u16)>(),
            bytes(48),
            0usize..8,
            0usize..48,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(DefaultBytesFast, DefaultBytesSlow, tuple, data, offset, len);
        });
}

#[test]
fn fields_beside_wide_padding() {
    check!()
        .with_generator((
            produce::<(u8, u8, u8, u8, u8, u8)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(WidePadFast, WidePadSlow, tuple, data, offset, len);
        });
}

#[test]
fn byte_runs_with_an_endian_expression() {
    check!()
        .with_generator((
            produce::<(u8, u16, u32, u8)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(EndianExprFast, EndianExprSlow, tuple, data, offset, len);
        });
}

#[test]
fn lsb0_runs_with_an_endian_expression() {
    check!()
        .with_generator((
            produce::<(u8, u16, u32, u8)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(
                LsbEndianExprFast,
                LsbEndianExprSlow,
                tuple,
                data,
                offset,
                len
            );
        });
}

#[test]
fn lsb0_runs_with_a_bit_order_expression() {
    check!()
        .with_generator((
            produce::<(u8, u8, u16, u8)>(),
            bytes(12),
            0usize..8,
            0usize..8,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(OrderExprFast, OrderExprSlow, tuple, data, offset, len);
        });
}

#[test]
fn runs_with_assertions() {
    check!()
        .with_generator((
            produce::<(u8, u8, u16, u8, u16, u8)>(),
            bytes(10),
            0usize..8,
            0usize..10,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len, passes)| {
            let (a, b, c, _, e, f) = tuple;
            let tuple = if passes {
                (a % 10, b % 16, c & !1, 0x12, e % 4096, 1 + f % 15)
            } else {
                tuple
            };
            assert_twins!(AssertFast, AssertSlow, tuple, data, offset, len);
        });
}

#[test]
fn lsb0_runs_with_assertions() {
    check!()
        .with_generator((
            produce::<(u8, u16, u8, u8)>(),
            bytes(8),
            0usize..8,
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len, passes)| {
            let (a, b, _, d) = tuple;
            let tuple = if passes {
                (a % 10, b % 4096, 0x34, d | 0x10)
            } else {
                tuple
            };
            assert_twins!(LsbAssertFast, LsbAssertSlow, tuple, data, offset, len);
        });
}

#[test]
fn counts_of_primitives() {
    // A case reads up to 1200 bytes, so one second gives too few cases.
    check!()
        .with_generator((0u8..8, bytes(1200), 0usize..8, 0usize..64))
        .with_iterations(256)
        .cloned()
        .for_each(|(n, data, offset, len)| {
            let n_usize = usize::from(n);
            let tuple = (
                n,
                vec![0x1234u16; n_usize],
                vec![-5i32; n_usize],
                vec![u64::MAX; n_usize],
                vec![7u16; n_usize * 40],
                vec![1.5f32; n_usize],
                vec![-1i8; n_usize],
            );
            assert_twins!(CountFast, CountSlow, tuple, data, offset, len);
        });
}

#[test]
fn read_all_bytes() {
    check!()
        .with_generator((
            produce::<(u8, u8, Vec<u8>)>(),
            bytes(32),
            0usize..8,
            0usize..40,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(ReadAllFast, ReadAllSlow, tuple, data, offset, len);
        });
}

#[test]
fn enums_of_bit_runs() {
    check!()
        .with_generator((
            produce::<(u8, u8, u16, u64, bool)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(EnumFast, EnumSlow, tuple, data, offset, len);
        });
}

#[test]
fn bit_fields_in_runs() {
    check!()
        .with_generator((
            produce::<(bool, u8, u8, u8, u8, u16, bool)>(),
            bytes(8),
            0usize..8,
            0usize..8,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(
                BitFieldFast,
                BitFieldSlow,
                tuple,
                data,
                offset,
                len,
                assert_same_read_but_short
            );
        });
}

#[test]
fn runs_with_order_from_ctx() {
    check!()
        .with_generator((
            produce::<(u8, u16, bool, u8, u64, u8)>(),
            bytes(12),
            0usize..8,
            produce::<bool>(),
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(tuple, data, offset, little, lsb)| {
            let endian = if little { Endian::Little } else { Endian::Big };
            let order = if lsb { Order::Lsb0 } else { Order::Msb0 };
            let ctx = (endian, order);
            assert_same_read(
                read_at::<CtxFast, _>(&data, offset, ctx),
                read_at::<CtxSlow, _>(&data, offset, ctx),
            );
            assert_same_write_back::<CtxFast, CtxSlow, _>(&data, offset, ctx);
            let fast = CtxFast::new(tuple);
            let slow = CtxSlow::new(tuple);
            assert_same_write(write_at(&fast, offset, ctx), write_at(&slow, offset, ctx));
        });
}

#[test]
fn runs_with_padding_at_the_limit() {
    check!()
        .with_generator((
            produce::<(u8, u8, u8, u8)>(),
            bytes(10),
            0usize..8,
            0usize..10,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(PadFast, PadSlow, tuple, data, offset, len);
        });
}

#[test]
fn runs_after_bits_of_the_other_order() {
    check!()
        .with_generator((
            produce::<(
                (u8, u8, u8, u16, u8, u16, u16),
                (u32, u8, u16, u16, u8, u8, u8),
            )>(),
            bytes(32),
            0usize..8,
            0usize..32,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            let ((a, b, c, d, e, f, g), (h, i, j, k, l, m, n)) = tuple;
            let tuple = (a, b, c, d, e, f, g, h, i, j, k, l, m, n);
            assert_twins!(MixedOrderFast, MixedOrderSlow, tuple, data, offset, len);
        });
}

#[test]
fn byte_arrays() {
    check!()
        .with_generator((
            produce::<([u8; 4], u8, [u8; 3], u8, u16, [u8; 1])>(),
            bytes(16),
            0usize..8,
            0usize..16,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(ArraysFast, ArraysSlow, tuple, data, offset, len);
        });
}

#[test]
fn runs_with_wide_bools() {
    check!()
        .with_generator((
            produce::<(u8, bool, bool, bool, u8)>(),
            bytes(6),
            0usize..8,
            0usize..6,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(
                WideBoolFast,
                WideBoolSlow,
                tuple,
                data,
                offset,
                len,
                assert_same_read_but_short
            );
        });
}

#[test]
fn enums_with_a_wide_id() {
    check!()
        .with_generator((
            produce::<(u8, u16, u8, bool, u64)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(WideIdFast, WideIdSlow, tuple, data, offset, len);
        });
}

#[test]
fn runs_of_only_bit_fields() {
    check!()
        .with_generator((
            produce::<(u8, u8, u8, u64, bool, u8)>(),
            bytes(18),
            0usize..8,
            0usize..18,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(
                OnlyBitFieldsFast,
                OnlyBitFieldsSlow,
                tuple,
                data,
                offset,
                len
            );
        });
}

#[test]
fn byte_runs_with_endian_from_ctx() {
    check!()
        .with_generator((
            produce::<(u16, i32, u128)>(),
            bytes(32),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(tuple, data, offset, little)| {
            let ctx = if little { Endian::Little } else { Endian::Big };
            assert_same_read(
                read_at::<CtxBytesFast, _>(&data, offset, ctx),
                read_at::<CtxBytesSlow, _>(&data, offset, ctx),
            );
            assert_same_write_back::<CtxBytesFast, CtxBytesSlow, _>(&data, offset, ctx);
            let fast = CtxBytesFast::new(tuple);
            let slow = CtxBytesSlow::new(tuple);
            assert_same_write(write_at(&fast, offset, ctx), write_at(&slow, offset, ctx));
        });
}

#[test]
fn runs_in_generic_types() {
    check!()
        .with_generator((
            produce::<(u8, bool, u8, u32, u16, u32, u8, u16)>(),
            bytes(20),
            0usize..8,
            0usize..20,
        ))
        .cloned()
        .for_each(|((a, b, c, d, e, f, g, h), data, offset, len)| {
            let flag = if b { Flag::On } else { Flag::Off };
            assert_twins!(
                GenericFast<u32, Flag>,
                GenericSlow<u32, Flag>,
                (a, flag, c, d, e, f, g, h),
                data.clone(),
                offset,
                len
            );
            assert_twins!(
                GenericFast<bool, Whole>,
                GenericSlow<bool, Whole>,
                (a, Whole(c, a), c, b, e, f, g, h),
                data,
                offset,
                len
            );
        });
}

#[test]
fn enums_with_a_u32_id() {
    check!()
        .with_generator((
            produce::<(u8, u32, u8, bool)>(),
            bytes(8),
            0usize..8,
            0usize..8,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(Id32Fast, Id32Slow, tuple, data.clone(), offset, len);
            assert_twins!(Id32FullFast, Id32FullSlow, tuple, data, offset, len);
        });
}

#[test]
fn enums_with_a_u64_id() {
    check!()
        .with_generator((
            produce::<(u8, u64, u8, bool)>(),
            bytes(12),
            0usize..8,
            0usize..12,
        ))
        .cloned()
        .for_each(|(tuple, data, offset, len)| {
            assert_twins!(Id64Fast, Id64Slow, tuple, data.clone(), offset, len);
            assert_twins!(Id64WideFast, Id64WideSlow, tuple, data, offset, len);
        });
}
