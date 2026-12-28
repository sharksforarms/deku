//! Adjacent little-endian `Lsb0` bit fields, which one read of a
//! little-endian integer serves where the cursor is at a byte boundary.
//! `seek_from_current = "0"` is the control: it keeps a field out of a run.
#![cfg(all(feature = "alloc", feature = "bits"))]

use core::sync::atomic::{AtomicBool, Ordering};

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

/// A run that would end inside a byte gives up its last fields.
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

macro_rules! packed_ctx {
    ($name:ident, $($extra:tt)*) => {
        /// `Batched` with its byte and bit order from a `ctx`, as a format
        /// that comes in both byte orders reads it.
        #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
        #[deku(
            endian = "endian",
            bit_order = "order",
            ctx = "endian: deku::ctx::Endian, order: deku::ctx::Order"
        )]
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

        impl $name {
            fn fields(&self) -> (u8, u16, u8, u8, bool, u8, u16) {
                (
                    self.flag,
                    self.function_length,
                    self.saved_float,
                    self.saved_integer,
                    self.homes,
                    self.link,
                    self.frame_size,
                )
            }
        }
    };
}

packed_ctx!(CtxBatched,);
packed_ctx!(CtxUnbatched, , seek_from_current = "0");

/// Only the byte order comes from a `ctx`.
macro_rules! ctx_endian_only {
    ($name:ident, $($extra:tt)*) => {
        #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "endian", bit_order = "lsb", ctx = "endian: deku::ctx::Endian")]
        struct $name {
            #[deku(bits = 5 $($extra)*)]
            a: u8,
            #[deku(bits = 11 $($extra)*)]
            b: u16,
        }
    };
}

ctx_endian_only!(CtxEndianOnly,);
ctx_endian_only!(CtxEndianOnlyUnbatched, , seek_from_current = "0");

const CTX_ORDERS: [(deku::ctx::Endian, deku::ctx::Order); 4] = [
    (deku::ctx::Endian::Little, deku::ctx::Order::Lsb0),
    (deku::ctx::Endian::Little, deku::ctx::Order::Msb0),
    (deku::ctx::Endian::Big, deku::ctx::Order::Lsb0),
    (deku::ctx::Endian::Big, deku::ctx::Order::Msb0),
];

fn read_ctx<T, Ctx>(data: &[u8], ctx: Ctx) -> T
where
    T: for<'a> DekuReader<'a, Ctx>,
{
    let mut cursor = deku::no_std_io::Cursor::new(data);
    let mut reader = Reader::new(&mut cursor);
    T::from_reader_with_ctx(&mut reader, ctx).unwrap()
}

/// The bytes, or the error, as `Debug`: a big-endian field narrower than
/// its type can read a value its own write refuses, in or out of a run.
fn write_ctx<T, Ctx>(value: &T, ctx: Ctx) -> String
where
    T: DekuWriter<Ctx>,
{
    let mut out = deku::no_std_io::Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    let written = value
        .to_writer(&mut writer, ctx)
        .and_then(|()| writer.finalize());
    format!("{written:?} {:?}", out.into_inner())
}

#[test]
fn a_ctx_run_reads_and_writes_as_its_fields_do_in_each_order() {
    for ctx in CTX_ORDERS {
        for seed in 1..5_000u32 {
            let data = wire(4, seed);
            let batched: CtxBatched = read_ctx(&data, ctx);
            let plain: CtxUnbatched = read_ctx(&data, ctx);
            assert_eq!(batched.fields(), plain.fields(), "{ctx:?} seed {seed}");
            assert_eq!(
                write_ctx(&batched, ctx),
                write_ctx(&plain, ctx),
                "{ctx:?} seed {seed}"
            );
        }
    }
}

#[test]
fn a_ctx_run_in_little_endian_lsb0_reads_and_writes_as_the_literal_run() {
    for seed in 1..5_000u32 {
        let data = wire(4, seed);
        let ctx: CtxBatched = read_ctx(&data, CTX_ORDERS[0]);
        let (_, literal) = Batched::from_bytes((&data, 0)).unwrap();
        assert_eq!(
            ctx.fields(),
            (
                literal.flag,
                literal.function_length,
                literal.saved_float,
                literal.saved_integer,
                literal.homes,
                literal.link,
                literal.frame_size
            ),
            "seed {seed}"
        );
        assert_eq!(
            write_ctx(&ctx, CTX_ORDERS[0]),
            format!("Ok(()) {data:?}"),
            "seed {seed}"
        );
    }
}

#[test]
fn a_run_with_only_a_ctx_endian_reads_and_writes_as_its_fields_do() {
    use deku::ctx::Endian;
    for endian in [Endian::Little, Endian::Big] {
        for seed in 1..5_000u32 {
            let data = wire(2, seed);
            let batched: CtxEndianOnly = read_ctx(&data, endian);
            let plain: CtxEndianOnlyUnbatched = read_ctx(&data, endian);
            assert_eq!(
                (batched.a, batched.b),
                (plain.a, plain.b),
                "{endian:?} seed {seed}"
            );
            assert_eq!(
                write_ctx(&batched, endian),
                write_ctx(&plain, endian),
                "{endian:?} seed {seed}"
            );
        }
    }
}

// A `u8` too wide for its bits is refused with the message of its own write.
#[test]
fn an_endian_expression_is_evaluated_for_each_field() {
    use deku::ctx::Endian;

    fn next_endian() -> Endian {
        static BIG: AtomicBool = AtomicBool::new(false);
        if BIG.fetch_xor(true, Ordering::Relaxed) {
            Endian::Big
        } else {
            Endian::Little
        }
    }

    #[derive(Debug, PartialEq, DekuRead)]
    #[deku(endian = "next_endian()", bit_order = "lsb")]
    struct Pair {
        #[deku(bits = 16)]
        first: u16,
        #[deku(bits = 16)]
        second: u16,
    }

    let (_, pair) = Pair::from_bytes((&[0x12, 0x34, 0x56, 0x78], 0)).unwrap();
    assert_eq!(
        pair,
        Pair {
            first: 0x3412,
            second: 0x5678
        }
    );
}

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
fn a_plain_integer_mid_byte_writes_where_the_reader_reads() {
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
    assert_eq!(bytes, [0x31, 0x42]);
}
