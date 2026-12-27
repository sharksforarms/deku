//! As `test_prop_runs.rs`, for the byte runs and counts of a build without the
//! `bits` feature, where a reader and a writer keep no bits between fields.
#![cfg(all(feature = "alloc", not(feature = "bits"), not(miri)))]

extern crate alloc;

use alloc::{format, string::String, vec, vec::Vec};

use bolero::{ValueGenerator, check, produce};
use deku::prelude::*;

/// Declares a struct and its twin, whose fields keep their own reads.
macro_rules! byte_run {
    ($name:ident $(, $extra:tt)*) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        #[deku(endian = "little")]
        struct $name {
            $(#[deku($extra = "0")])*
            a: u16,
            $(#[deku($extra = "0")])*
            b: i64,
            #[deku(assert = "*c != 3" $(, $extra = "0")*)]
            c: u8,
            $(#[deku($extra = "0")])*
            d: [u8; 3],
            #[deku(endian = "big" $(, $extra = "0")*)]
            e: i32,
            #[deku(endian = "big" $(, $extra = "0")*)]
            f: u128,
            #[deku(pad_bytes_before = "1" $(, $extra = "0")*)]
            g: u16,
            $(#[deku($extra = "0")])*
            h: bool,
            $(#[deku($extra = "0")])*
            i: u32,
            $(#[deku($extra = "0")])*
            j: i8,
        }
    };
}

byte_run!(Fast);
byte_run!(Slow, seek_from_current);

/// As `byte_run`, for a count, which a `ctx` keeps out of the bulk read.
macro_rules! counted {
    ($name:ident, $endian:meta) => {
        #[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]
        struct $name {
            n: u8,
            #[deku(count = "n")]
            #[$endian]
            a: Vec<u16>,
            #[deku(count = "*n as usize * 5")]
            #[$endian]
            b: Vec<f64>,
        }
    };
}

counted!(CountFast, deku(endian = "big"));
counted!(CountSlow, deku(ctx = "deku::ctx::Endian::Big"));

/// The debug text of `value` with the names of the twins made the same. A
/// run reports its own size in `Incomplete`, so the text leaves the size out.
fn text<T: core::fmt::Debug>(value: &T) -> String {
    let text = format!("{value:?}").replace("Slow", "Fast");
    match text.find("Incomplete(NeedSize") {
        Some(at) => format!("{}Incomplete", &text[..at]),
        None => text,
    }
}

/// Asserts that `F` and `S` read the same from `data`, and write the same.
fn assert_same<F, S>(data: &[u8])
where
    F: for<'a> DekuContainerRead<'a> + DekuContainerWrite + core::fmt::Debug,
    S: for<'a> DekuContainerRead<'a> + DekuContainerWrite + core::fmt::Debug,
{
    let fast = F::from_bytes((data, 0));
    let slow = S::from_bytes((data, 0));
    assert_eq!(text(&fast), text(&slow));
    if let (Ok((_, fast)), Ok((_, slow))) = (fast, slow) {
        assert_eq!(fast.to_bytes(), slow.to_bytes());
        for len in [0, 9, 64] {
            let mut fast_buf = vec![0u8; len];
            let mut slow_buf = vec![0u8; len];
            assert_eq!(
                fast.to_slice(&mut fast_buf).is_ok(),
                slow.to_slice(&mut slow_buf).is_ok()
            );
            assert_eq!(fast_buf, slow_buf);
        }
    }
}

/// Random input bytes, fewer than `max` of them.
fn bytes(max: usize) -> impl ValueGenerator<Output = Vec<u8>> {
    produce::<Vec<u8>>().with().len(0..max)
}

#[test]
fn byte_runs() {
    check!()
        .with_generator((bytes(64), produce::<bool>()))
        .cloned()
        .for_each(|(mut data, flag)| {
            // Few random bytes are a `bool`.
            if let Some(byte) = data.get_mut(37) {
                *byte = flag.into();
            }
            assert_same::<Fast, Slow>(&data);
        });
}

#[test]
fn counts_of_primitives() {
    check!()
        .with_generator((0u8..12, bytes(600)))
        .with_iterations(1024)
        .cloned()
        .for_each(|(n, mut data)| {
            data.insert(0, n);
            assert_same::<CountFast, CountSlow>(&data);
        });
}
