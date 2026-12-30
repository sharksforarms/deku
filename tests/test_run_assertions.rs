//! A field with `assert` or `assert_eq` joins a run, which checks the
//! assertion once it has read the field and before it writes it. The
//! errors are those of the field's own read and write.
#![cfg(all(feature = "alloc", feature = "bits"))]

use deku::prelude::*;

macro_rules! checked {
    ($name:ident, $($extra:tt)*) => {
        #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "big")]
        struct $name {
            #[deku(bits = 6, assert_eq = "18" $($extra)*)]
            opcode: u8,
            #[deku(bits = 24 $($extra)*)]
            offset: u32,
            #[deku(bits = 2, assert = "*link <= 1" $($extra)*)]
            link: u8,
        }
    };
}

checked!(Batched,);
checked!(Unbatched, , seek_from_current = "0");

macro_rules! checked_lsb {
    ($name:ident, $($extra:tt)*) => {
        #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "little", bit_order = "lsb")]
        struct $name {
            #[deku(bits = 24 $($extra)*)]
            offset: u32,
            #[deku(bits = 8, assert_eq = "0xeb" $($extra)*)]
            opcode: u8,
        }
    };
}

checked_lsb!(LsbBatched,);
checked_lsb!(LsbUnbatched, , seek_from_current = "0");

#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
#[deku(endian = "big")]
struct Bytes {
    #[deku(assert_eq = "0xcafe")]
    magic: u16,
    #[deku(assert = "*length < 100")]
    length: u32,
}

#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
#[deku(endian = "big")]
struct BytesUnbatched {
    #[deku(assert_eq = "0xcafe", seek_from_current = "0")]
    magic: u16,
    #[deku(assert = "*length < 100", seek_from_current = "0")]
    length: u32,
}

fn wire(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

/// Each read gives the value or the error the field's own reads give.
#[test]
fn an_assertion_in_a_run_accepts_and_refuses_as_its_field() {
    for seed in 1..20_000u32 {
        let mut data = wire(4, seed);
        // Make about half the words pass the opcode.
        if seed % 2 == 0 {
            data[0] = 18 << 2 | (data[0] & 3);
        }
        let batched = Batched::from_bytes((&data, 0)).map(|(_, v)| v);
        let plain = Unbatched::from_bytes((&data, 0)).map(|(_, v)| v);
        assert_eq!(
            format!("{batched:?}").replace("Batched", ""),
            format!("{plain:?}").replace("Unbatched", ""),
            "seed {seed}"
        );

        if seed % 2 == 0 {
            data[3] = 0xeb;
        }
        let batched = LsbBatched::from_bytes((&data, 0)).map(|(_, v)| v);
        let plain = LsbUnbatched::from_bytes((&data, 0)).map(|(_, v)| v);
        assert_eq!(
            format!("{batched:?}").replace("Batched", ""),
            format!("{plain:?}").replace("Unbatched", ""),
            "seed {seed}"
        );

        let mut bytes = wire(6, seed);
        if seed % 2 == 0 {
            bytes[..2].copy_from_slice(&[0xca, 0xfe]);
            bytes[2..5].fill(0);
        }
        let batched = Bytes::from_bytes((&bytes, 0)).map(|(_, v)| v);
        let plain = BytesUnbatched::from_bytes((&bytes, 0)).map(|(_, v)| v);
        assert_eq!(
            format!("{batched:?}").replace("Batched", ""),
            format!("{plain:?}").replace("Unbatched", ""),
            "seed {seed}"
        );
    }
}

#[test]
fn an_assertion_in_a_run_refuses_a_write_as_its_field() {
    let good = Batched {
        opcode: 18,
        offset: 5,
        link: 1,
    };
    assert_eq!(
        good.to_bytes().unwrap(),
        Unbatched {
            opcode: 18,
            offset: 5,
            link: 1
        }
        .to_bytes()
        .unwrap()
    );
    for (opcode, link) in [(17, 1), (18, 2)] {
        let batched = Batched {
            opcode,
            offset: 5,
            link,
        }
        .to_bytes();
        let plain = Unbatched {
            opcode,
            offset: 5,
            link,
        }
        .to_bytes();
        assert!(batched.is_err());
        assert_eq!(
            format!("{batched:?}").replace("Batched", ""),
            format!("{plain:?}").replace("Unbatched", "")
        );
    }
    let batched = LsbBatched {
        offset: 1,
        opcode: 0xea,
    }
    .to_bytes();
    let plain = LsbUnbatched {
        offset: 1,
        opcode: 0xea,
    }
    .to_bytes();
    assert!(batched.is_err());
    assert_eq!(
        format!("{batched:?}").replace("Batched", ""),
        format!("{plain:?}").replace("Unbatched", "")
    );
}

// A failed assertion is reported before a later field of the run runs short.
#[test]
fn an_assertion_fails_before_a_short_read() {
    #[allow(dead_code)]
    #[derive(Debug, DekuRead)]
    #[deku(endian = "big")]
    struct Short {
        #[deku(bits = 4, assert = "*a < 10")]
        a: u8,
        #[deku(bits = 12)]
        b: u16,
    }
    let result = Short::from_bytes((&[0xf0], 0));
    assert!(matches!(result, Err(DekuError::Assertion(_))), "{result:?}");
}

#[test]
fn an_invalid_bool_precedes_a_truncated_asserted_suffix() {
    #[derive(Debug, DekuRead)]
    #[deku(endian = "big")]
    #[allow(dead_code)]
    struct Packet {
        #[deku(bits = 2)]
        valid: bool,
        #[deku(bits = 14, assert_eq = "0")]
        value: u16,
    }

    let result = Packet::from_bytes((&[0x80], 0));
    assert!(matches!(result, Err(DekuError::Parse(_))), "{result:?}");
}

// A write reports the first field that fails, as the field writes do.
#[test]
fn a_write_reports_the_first_failing_field() {
    #[derive(Debug, DekuWrite)]
    #[deku(endian = "big")]
    struct Both {
        #[deku(bits = 4)]
        a: u8,
        #[deku(bits = 4, assert_eq = "0")]
        b: u8,
    }
    let result = Both { a: 16, b: 1 }.to_bytes();
    assert!(
        matches!(result, Err(DekuError::InvalidParam(_))),
        "{result:?}"
    );
}

#[test]
fn lsb_assertions_run_once_aligned_or_not() {
    use std::cell::Cell;

    #[derive(DekuRead)]
    #[deku(endian = "little", bit_order = "lsb", ctx = "calls: &Cell<usize>")]
    struct Pair {
        #[deku(bits = 4)]
        a: u8,
        #[deku(bits = 4, assert = "{ calls.set(calls.get() + 1); *a == *b }")]
        b: u8,
    }

    for (offset, probe) in [(0, false), (4, false), (0, true)] {
        let mut reader = Reader::new(deku::no_std_io::Cursor::new([0; 2]));
        reader.skip_bits(offset, deku::ctx::Order::Lsb0).unwrap();
        if probe {
            assert!(!reader.try_end().unwrap());
        }
        let calls = Cell::new(0);
        let pair = Pair::from_reader_with_ctx(&mut reader, &calls).unwrap();
        assert_eq!((pair.a, pair.b), (0, 0));
        assert_eq!(calls.get(), 1);
    }
}

#[test]
fn a_failed_assertion_precedes_truncated_trailing_padding() {
    #[derive(Debug, DekuRead, PartialEq)]
    #[deku(endian = "big")]
    struct Padded {
        #[deku(bits = 4)]
        a: u8,
        #[deku(bits = 4, assert_eq = "0", pad_bits_after = "4")]
        b: u8,
    }

    assert!(matches!(
        Padded::from_bytes((&[0x01], 0)),
        Err(DekuError::Assertion(_))
    ));
    assert!(matches!(
        Padded::from_bytes((&[0x00], 0)),
        Err(DekuError::Incomplete(_))
    ));
}

#[test]
fn writer_assertions_see_the_preceding_write() {
    #[derive(DekuWrite)]
    #[deku(endian = "big")]
    struct Msb {
        #[deku(bits = 8)]
        a: u8,
        #[deku(bits = 4, assert = "deku::writer.bits_written == 8")]
        b: u8,
    }

    #[derive(DekuWrite)]
    #[deku(endian = "little", bit_order = "lsb")]
    struct Lsb {
        #[deku(bits = 8)]
        a: u8,
        #[deku(bits = 8, assert = "deku::writer.bits_written == 8")]
        b: u8,
    }

    assert_eq!(Msb { a: 1, b: 2 }.to_bytes().unwrap(), [1, 0x20]);
    assert_eq!(Lsb { a: 1, b: 2 }.to_bytes().unwrap(), [1, 2]);
}

#[test]
fn earlier_writes_precede_later_assertions() {
    let msb = Batched {
        opcode: 18,
        offset: 5,
        link: 2,
    };
    let lsb = LsbBatched {
        offset: 1,
        opcode: 0xea,
    };
    for result in [msb.to_slice(&mut []), lsb.to_slice(&mut [])] {
        assert_eq!(
            result,
            Err(DekuError::Io(deku::no_std_io::ErrorKind::WriteZero))
        );
    }

    // A failing assertion leaves the preceding complete bytes in the output.
    let mut buf = [0xff; 4];
    assert!(matches!(
        lsb.to_slice(&mut buf),
        Err(DekuError::Assertion(_))
    ));
    assert_eq!(buf, [1, 0, 0, 0xff]);
}

#[test]
fn earlier_msb0_writes_precede_later_width_errors() {
    #[derive(DekuWrite)]
    #[deku(endian = "big")]
    struct Packet {
        #[deku(assert_eq = "1")]
        first: u8,
        #[deku(bits = 4)]
        second: u8,
    }

    let packet = Packet {
        first: 1,
        second: 16,
    };
    assert_eq!(
        packet.to_slice(&mut []),
        Err(DekuError::Io(deku::no_std_io::ErrorKind::WriteZero))
    );
    let mut output = [0xee];
    assert!(matches!(
        packet.to_slice(&mut output),
        Err(DekuError::InvalidParam(_))
    ));
    assert_eq!(output, [1]);
}

#[test]
fn a_failed_asserted_msb0_batch_keeps_its_suffix_validation() {
    #[derive(Debug, DekuWrite)]
    #[deku(endian = "big")]
    struct Packet {
        #[deku(assert_eq = "1")]
        prefix: u8,
        middle: u8,
        #[deku(bits = 4)]
        too_wide: u8,
    }

    let mut output = [0];
    let result = Packet {
        prefix: 1,
        middle: 2,
        too_wide: 16,
    }
    .to_slice(&mut output);

    assert!(
        matches!(result, Err(DekuError::InvalidParam(_))),
        "{result:?}"
    );
    assert_eq!(output, [1]);
}

#[test]
fn an_asserted_prefix_does_not_shorten_a_capped_suffix_batch() {
    #[derive(Debug, DekuWrite)]
    #[deku(endian = "big")]
    struct Packet {
        #[deku(assert_eq = "1")]
        prefix: u8,
        a: u8,
        b: u8,
        c: u8,
        d: u8,
        e: u8,
        f: u8,
        g: u8,
        #[deku(bits = 4)]
        too_wide: u8,
    }

    let mut output = [0];
    let result = Packet {
        prefix: 1,
        a: 0,
        b: 0,
        c: 0,
        d: 0,
        e: 0,
        f: 0,
        g: 0,
        too_wide: 16,
    }
    .to_slice(&mut output);

    assert!(
        matches!(result, Err(DekuError::InvalidParam(_))),
        "{result:?}"
    );
    assert_eq!(output, [1]);
}

#[test]
fn leading_padding_is_written_before_the_assertion() {
    #[derive(DekuWrite)]
    #[deku(endian = "big")]
    struct Padded {
        #[deku(bits = 4, seek_from_current = "0")]
        lead: u8,
        #[deku(pad_bits_before = "4", bits = 4, assert_eq = "0")]
        value: u8,
        #[deku(bits = 4)]
        tail: u8,
    }

    let packet = Padded {
        lead: 1,
        value: 1,
        tail: 2,
    };
    assert_eq!(
        packet.to_slice(&mut []),
        Err(DekuError::Io(deku::no_std_io::ErrorKind::WriteZero))
    );
}
