//! Property tests of the `DekuReader` and `DekuWriter` impls in `src/impls`:
//! what a type writes, it reads back, and what it reads, it writes back.
#![cfg(all(feature = "alloc", feature = "bits", not(miri)))]

use bolero::{ValueGenerator, check, produce};
use deku::ctx::{BitSize, ByteSize, Endian, Limit, Order};
use deku::no_std_io::Cursor;
use deku::prelude::*;

// Each property runs for one second. `BOLERO_RANDOM_ITERATIONS` or
// `BOLERO_RANDOM_TEST_TIME_MS` sets the time. A failure prints its shrunk
// input and the `BOLERO_RANDOM_SEED` that finds it again.

/// Random input bytes, fewer than `max` of them.
fn bytes(max: usize) -> impl ValueGenerator<Output = Vec<u8>> {
    produce::<Vec<u8>>().with().len(0..max)
}

fn endian(little: bool) -> Endian {
    if little { Endian::Little } else { Endian::Big }
}

fn order(lsb: bool) -> Order {
    if lsb { Order::Lsb0 } else { Order::Msb0 }
}

/// An integer that can be cut to its low `bits` bits.
trait Fit: Sized {
    const WIDTH: usize;
    /// The value that `bits` bits hold: the low bits of an unsigned value,
    /// or the low bits sign-extended for a signed value.
    fn fit(self, bits: usize) -> Self;
    fn is_negative(&self) -> bool;
}

macro_rules! fit_unsigned {
    ($($typ:ty),*) => {$(
        impl Fit for $typ {
            const WIDTH: usize = <$typ>::BITS as usize;
            fn fit(self, bits: usize) -> Self {
                if bits == Self::WIDTH { self } else { self & ((1 << bits) - 1) }
            }
            fn is_negative(&self) -> bool {
                false
            }
        }
    )*};
}

macro_rules! fit_signed {
    ($($typ:ty),*) => {$(
        impl Fit for $typ {
            const WIDTH: usize = <$typ>::BITS as usize;
            fn fit(self, bits: usize) -> Self {
                let unused = Self::WIDTH - bits;
                (self << unused) >> unused
            }
            fn is_negative(&self) -> bool {
                *self < 0
            }
        }
    )*};
}

fit_unsigned!(u8, u16, u32, u64, u128, usize);
fit_signed!(i8, i16, i32, i64, i128, isize);

/// Known bug: a signed value read in `bits` bits sign-extends, but the
/// write of a negative value in `bits` bits fails.
fn writes_back<T: Fit>(value: &T) -> bool {
    !value.is_negative()
}

/// Known bug: `Endian::Big` with `Order::Lsb0` does not round-trip a bit
/// size above 8 that is less than the width of the type.
fn big_lsb0_round_trips<T: Fit>(little: bool, lsb: bool, bits: usize) -> bool {
    little || !lsb || bits <= 8 || bits >= T::WIDTH
}

/// Writes `value` after `offset` zero bits, then reads it back with the
/// same ctx. Returns the value read and the bits read.
fn write_then_read<T, C>(value: &T, offset: usize, ctx: C, order: Order) -> (T, usize)
where
    T: DekuWriter<C> + for<'a> DekuReader<'a, C> + core::fmt::Debug,
    C: Copy + core::fmt::Debug,
{
    let mut out = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    if offset > 0 {
        0u8.to_writer(&mut writer, (Endian::Big, BitSize(offset), order))
            .unwrap();
    }
    value
        .to_writer(&mut writer, ctx)
        .unwrap_or_else(|e| panic!("{e:?}: write {value:?} with {ctx:?}"));
    writer.finalize().unwrap();

    let data = out.into_inner();
    let mut cursor = Cursor::new(data.as_slice());
    let mut reader = Reader::new(&mut cursor);
    if offset > 0 {
        u8::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(offset), order)).unwrap();
    }
    let back = T::from_reader_with_ctx(&mut reader, ctx).unwrap();
    (back, reader.bits_read)
}

/// Reads `offset` bits, a `T` with `ctx`, and then the rest of `data` in
/// chunks of up to 8 bits, and writes each of them back in turn. Where the
/// read of `T` succeeds, the bytes written must be `data`.
fn read_then_write<T, C>(data: &[u8], offset: usize, ctx: C, order: Order)
where
    T: DekuWriter<C> + for<'a> DekuReader<'a, C> + Fit + core::fmt::Debug,
    C: Copy + core::fmt::Debug,
{
    let chunk_ctx = |bits| (Endian::Big, BitSize(bits), order);
    let total = data.len() * 8;
    if offset > total {
        return;
    }
    let mut cursor = Cursor::new(data);
    let mut reader = Reader::new(&mut cursor);
    let head = if offset > 0 {
        u8::from_reader_with_ctx(&mut reader, chunk_ctx(offset)).unwrap()
    } else {
        0
    };
    let Ok(value) = T::from_reader_with_ctx(&mut reader, ctx) else {
        return;
    };
    if !writes_back(&value) {
        return;
    }
    let mut tail = Vec::new();
    while reader.bits_read < total {
        let bits = (total - reader.bits_read).min(8);
        tail.push((
            u8::from_reader_with_ctx(&mut reader, chunk_ctx(bits)).unwrap(),
            bits,
        ));
    }

    let mut out = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    if offset > 0 {
        head.to_writer(&mut writer, chunk_ctx(offset)).unwrap();
    }
    value
        .to_writer(&mut writer, ctx)
        .unwrap_or_else(|e| panic!("{e:?}: write {value:?} with {ctx:?} on {data:?}"));
    for (chunk, bits) in tail {
        chunk.to_writer(&mut writer, chunk_ctx(bits)).unwrap();
    }
    writer.finalize().unwrap();
    assert_eq!(out.into_inner(), data, "value {value:?}");
}

macro_rules! integer_properties {
    ($($module:ident: $typ:ty),* $(,)?) => {$(
        mod $module {
            use super::*;

            #[test]
            fn bits_round_trip() {
                check!()
                    .with_generator((
                        produce::<$typ>(),
                        1..=<$typ as Fit>::WIDTH,
                        0usize..8,
                        produce::<bool>(),
                        produce::<bool>(),
                    ))
                    .cloned()
                    .for_each(|(value, bits, offset, little, lsb)| {
                        let value = value.fit(bits);
                        if !writes_back(&value) || !big_lsb0_round_trips::<$typ>(little, lsb, bits) {
                            return;
                        }
                        let ctx = (endian(little), BitSize(bits), order(lsb));
                        let (back, read) =
                            write_then_read(&value, offset, ctx, order(lsb));
                        assert_eq!(back, value);
                        assert_eq!(read, offset + bits);
                    });
            }

            #[test]
            fn bytes_round_trip() {
                check!()
                    .with_generator((
                        produce::<$typ>(),
                        1..=<$typ as Fit>::WIDTH / 8,
                        0usize..8,
                        produce::<bool>(),
                    ))
                    .cloned()
                    .for_each(|(value, size, offset, little)| {
                        let value = value.fit(size * 8);
                        if !writes_back(&value) {
                            return;
                        }
                        let ctx = (endian(little), ByteSize(size));
                        let (back, read) =
                            write_then_read(&value, offset, ctx, Order::Msb0);
                        assert_eq!(back, value);
                        assert_eq!(read, offset + size * 8);
                    });
            }

            #[test]
            fn bits_read_then_write() {
                check!()
                    .with_generator((
                        bytes(24),
                        1..=<$typ as Fit>::WIDTH + 8,
                        0usize..8,
                        produce::<bool>(),
                        produce::<bool>(),
                    ))
                    .cloned()
                    .for_each(|(data, bits, offset, little, lsb)| {
                        if !big_lsb0_round_trips::<$typ>(little, lsb, bits) {
                            return;
                        }
                        let ctx = (endian(little), BitSize(bits), order(lsb));
                        read_then_write::<$typ, _>(&data, offset, ctx, order(lsb));
                    });
            }

            #[test]
            fn too_many_bits_is_an_error() {
                check!()
                    .with_generator((
                        bytes(24),
                        <$typ as Fit>::WIDTH + 1..<$typ as Fit>::WIDTH + 64,
                        produce::<bool>(),
                        produce::<bool>(),
                    ))
                    .cloned()
                    .for_each(|(data, bits, little, lsb)| {
                        let mut cursor = Cursor::new(data.as_slice());
                        let mut reader = Reader::new(&mut cursor);
                        let ctx = (endian(little), BitSize(bits), order(lsb));
                        assert!(<$typ>::from_reader_with_ctx(&mut reader, ctx).is_err());
                    });
            }
        }
    )*};
}

integer_properties!(
    p_u8: u8,
    p_u16: u16,
    p_u32: u32,
    p_u64: u64,
    p_u128: u128,
    p_usize: usize,
    p_i8: i8,
    p_i16: i16,
    p_i32: i32,
    p_i64: i64,
    p_i128: i128,
    p_isize: isize,
);

/// Writes `value` with `write_ctx` after `offset` zero bits in `Msb0`, then
/// reads it back with `read_ctx`.
fn round_trip<T, W, R>(value: &T, write_ctx: W, offset: usize, read_ctx: R) -> T
where
    T: DekuWriter<W> + for<'a> DekuReader<'a, R> + core::fmt::Debug,
{
    round_trip_in(Order::Msb0, value, write_ctx, offset, read_ctx)
}

/// As `round_trip`, with the `offset` zero bits in `order`.
fn round_trip_in<T, W, R>(order: Order, value: &T, write_ctx: W, offset: usize, read_ctx: R) -> T
where
    T: DekuWriter<W> + for<'a> DekuReader<'a, R> + core::fmt::Debug,
{
    let prefix_ctx = (Endian::Big, BitSize(offset), order);
    let mut out = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    if offset > 0 {
        0u8.to_writer(&mut writer, prefix_ctx).unwrap();
    }
    value
        .to_writer(&mut writer, write_ctx)
        .unwrap_or_else(|e| panic!("{e:?}: write {value:?}"));
    writer.finalize().unwrap();

    let data = out.into_inner();
    let mut cursor = Cursor::new(data.as_slice());
    let mut reader = Reader::new(&mut cursor);
    if offset > 0 {
        u8::from_reader_with_ctx(&mut reader, prefix_ctx).unwrap();
    }
    T::from_reader_with_ctx(&mut reader, read_ctx)
        .unwrap_or_else(|e| panic!("{e:?}: read {value:?} back from {data:?}"))
}

/// Reads a `T` from the start of `data`.
fn read<T: for<'a> DekuReader<'a, C>, C>(data: &[u8], ctx: C) -> Result<T, DekuError> {
    let mut cursor = Cursor::new(data);
    let mut reader = Reader::new(&mut cursor);
    T::from_reader_with_ctx(&mut reader, ctx)
}

/// A `Limit` with no predicate, as a count or a size.
type SizeLimit<T> = Limit<T, fn(&T) -> bool>;

#[test]
fn floats_round_trip() {
    check!()
        .with_generator((
            produce::<f32>(),
            produce::<f64>(),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(single, double, offset, little)| {
            let ctx = endian(little);
            assert_eq!(
                round_trip(&single, ctx, offset, ctx).to_bits(),
                single.to_bits()
            );
            assert_eq!(
                round_trip(&double, ctx, offset, ctx).to_bits(),
                double.to_bits()
            );
        });
}

#[test]
fn bools_round_trip() {
    check!()
        .with_generator((
            produce::<bool>(),
            1usize..=8,
            0usize..8,
            produce::<bool>(),
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(value, bits, offset, little, lsb)| {
            let ctx = (endian(little), BitSize(bits), order(lsb));
            assert_eq!(round_trip_in(order(lsb), &value, ctx, offset, ctx), value);
        });
}

/// Known bug, which master also has: where the order changes inside a byte
/// and the next field goes past that byte, the field does not read back.
/// A `u8` of 1 in 8 `Lsb0` bits after 1 `Msb0` bit reads back as 128.
#[test]
#[ignore = "known bug: a change of order inside a byte"]
fn orders_change_inside_a_byte() {
    check!()
        .with_generator((
            produce::<u8>(),
            1usize..=8,
            1usize..8,
            produce::<bool>(),
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(value, bits, offset, little, lsb)| {
            let value = value.fit(bits);
            let ctx = (endian(little), BitSize(bits), order(lsb));
            assert_eq!(round_trip_in(order(!lsb), &value, ctx, offset, ctx), value);
        });
}

#[test]
fn bools_read_only_zero_or_one() {
    check!().with_generator(bytes(3)).for_each(|data| {
        let value = read::<bool, _>(data, Endian::Big).ok();
        let expected = match data.first() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        };
        assert_eq!(value, expected);
    });
}

macro_rules! nonzero_properties {
    ($($name:ident: $typ:ty),* $(,)?) => {$(
        #[test]
        fn $name() {
            check!()
                .with_generator((produce::<$typ>(), 0usize..8, produce::<bool>()))
                .cloned()
                .for_each(|(value, offset, little)| {
                    let ctx = endian(little);
                    assert_eq!(round_trip(&value, ctx, offset, ctx), value);
                    let zero = vec![0u8; core::mem::size_of::<$typ>()];
                    assert!(read::<$typ, _>(&zero, ctx).is_err());
                });
        }
    )*};
}

nonzero_properties!(
    nonzero_u8: core::num::NonZeroU8,
    nonzero_u16: core::num::NonZeroU16,
    nonzero_u32: core::num::NonZeroU32,
    nonzero_u64: core::num::NonZeroU64,
    nonzero_u128: core::num::NonZeroU128,
    nonzero_usize: core::num::NonZeroUsize,
    nonzero_i8: core::num::NonZeroI8,
    nonzero_i16: core::num::NonZeroI16,
    nonzero_i32: core::num::NonZeroI32,
    nonzero_i64: core::num::NonZeroI64,
    nonzero_i128: core::num::NonZeroI128,
    nonzero_isize: core::num::NonZeroIsize,
);

#[test]
fn ip_addrs_round_trip() {
    check!()
        .with_generator((
            produce::<std::net::Ipv4Addr>(),
            produce::<std::net::Ipv6Addr>(),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(v4, v6, offset, little)| {
            let ctx = endian(little);
            assert_eq!(round_trip(&v4, ctx, offset, ctx), v4);
            assert_eq!(round_trip(&v6, ctx, offset, ctx), v6);
        });
}

#[test]
fn cstrings_round_trip() {
    check!()
        .with_generator((bytes(32), 0usize..8))
        .cloned()
        .for_each(|(mut text, offset)| {
            text.retain(|b| *b != 0);
            let value = std::ffi::CString::new(text).unwrap();
            let size = ByteSize(value.as_bytes_with_nul().len());
            assert_eq!(round_trip(&value, (), offset, ()), value);
            assert_eq!(round_trip(&value, (), offset, size), value);
        });
}

#[test]
fn cstrings_read_to_the_first_nul() {
    check!().with_generator(bytes(16)).for_each(|data| {
        let value = read::<std::ffi::CString, _>(data, ()).ok();
        let expected = data
            .iter()
            .position(|b| *b == 0)
            .map(|end| std::ffi::CString::new(&data[..end]).unwrap());
        assert_eq!(value, expected);
    });
}

#[test]
fn vecs_round_trip() {
    check!()
        .with_generator((
            produce::<Vec<u16>>().with().len(0usize..16),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(value, offset, little)| {
            let ctx = endian(little);
            let len = value.len();
            let count = (SizeLimit::<u16>::from(len), ctx);
            assert_eq!(round_trip(&value, ctx, offset, count), value);
            let size = (SizeLimit::<u16>::from(ByteSize(len * 2)), ctx);
            assert_eq!(round_trip(&value, ctx, offset, size), value);
            let size = (SizeLimit::<u16>::from(BitSize(len * 16)), ctx);
            assert_eq!(round_trip(&value, ctx, offset, size), value);
            if offset == 0 {
                let end = (SizeLimit::<u16>::End, ctx);
                assert_eq!(round_trip(&value, ctx, offset, end), value);
            }
        });
}

#[test]
fn vecs_read_until_a_predicate() {
    check!()
        .with_generator((bytes(32), 0usize..8))
        .cloned()
        .for_each(|(mut value, offset)| {
            value.retain(|b| *b != 0);
            value.push(0);
            let until = (Limit::from(|b: &u8| *b == 0), ());
            assert_eq!(round_trip(&value, (), offset, until), value);
        });
}

#[test]
fn arrays_and_tuples_round_trip() {
    check!()
        .with_generator((
            produce::<[u32; 5]>(),
            produce::<(u8, u16, i32, u64, i128)>(),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(array, tuple, offset, little)| {
            let ctx = endian(little);
            assert_eq!(round_trip(&array, ctx, offset, ctx), array);
            assert_eq!(round_trip(&tuple, ctx, offset, ctx), tuple);
        });
}

#[test]
fn options_round_trip() {
    check!()
        .with_generator((produce::<u32>(), 0usize..8, produce::<bool>()))
        .cloned()
        .for_each(|(value, offset, little)| {
            let ctx = endian(little);
            assert_eq!(round_trip(&Some(value), ctx, offset, ctx), Some(value));
        });
}

#[cfg(feature = "std")]
#[test]
fn hash_maps_and_sets_round_trip() {
    use std::collections::{HashMap, HashSet};
    check!()
        .with_generator((
            produce::<HashMap<u16, u32>>().with().len(0usize..16),
            produce::<HashSet<u32>>().with().len(0usize..16),
            0usize..8,
            produce::<bool>(),
        ))
        .cloned()
        .for_each(|(map, set, offset, little)| {
            let ctx = endian(little);
            let count = (SizeLimit::<(u16, u32)>::from(map.len()), ctx);
            assert_eq!(round_trip(&map, ctx, offset, count), map);
            let count = (SizeLimit::<u32>::from(set.len()), ctx);
            assert_eq!(round_trip(&set, ctx, offset, count), set);
        });
}
