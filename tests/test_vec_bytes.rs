//! `Vec<u8>` fields, whose bytes are read in one call.
#![cfg(feature = "alloc")]

use deku::prelude::*;
use hexlit::hex;

#[cfg(feature = "bits")]
#[test]
fn a_vec_inside_a_byte_reads_as_an_array() {
    #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
    struct Msb0 {
        #[deku(bits = 4)]
        first: u8,
        #[deku(count = "2")]
        rest: Vec<u8>,
    }
    #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
    #[deku(bit_order = "lsb")]
    struct Lsb0 {
        #[deku(bits = 4)]
        first: u8,
        #[deku(count = "2")]
        rest: Vec<u8>,
    }

    let msb0 = Msb0 {
        first: 0xb,
        rest: vec![0x5c, 0x72],
    };
    assert_eq!(Msb0::from_bytes((&hex!("b5c729"), 0)).unwrap().1, msb0);
    assert_eq!(msb0.to_bytes().unwrap(), hex!("b5c720"));

    let lsb0 = Lsb0 {
        first: 0x5,
        rest: vec![0x7b, 0x9c],
    };
    assert_eq!(Lsb0::from_bytes((&hex!("b5c729"), 0)).unwrap().1, lsb0);
    assert_eq!(lsb0.to_bytes().unwrap(), hex!("b5c709"));
}

#[cfg(feature = "bits")]
#[test]
fn a_vec_reads_to_the_end_in_its_bit_order() {
    #[derive(Debug, PartialEq, DekuRead)]
    #[deku(bit_order = "lsb")]
    struct Lsb0 {
        #[deku(bits = 4)]
        first: u8,
        #[deku(bits = 4)]
        second: u8,
        #[deku(bits = 4)]
        third: u8,
        #[deku(bits = 4, read_all)]
        rest: Vec<u8>,
    }
    let expected = Lsb0 {
        first: 0x5,
        second: 0xb,
        third: 0x7,
        rest: vec![0xc, 0x9, 0x2],
    };
    assert_eq!(Lsb0::from_bytes((&hex!("b5c729"), 0)).unwrap().1, expected);
}

#[cfg(feature = "bits")]
#[test]
fn a_vec_uses_its_bits() {
    #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
    struct Narrow {
        #[deku(bits = 5, count = "2")]
        values: Vec<u8>,
    }
    let narrow = Narrow {
        values: vec![0b10110, 0b10111],
    };
    assert_eq!(Narrow::from_bytes((&hex!("b5c7"), 0)).unwrap().1, narrow);
    assert_eq!(narrow.to_bytes().unwrap(), hex!("b5c0"));
}

#[test]
fn a_vec_uses_the_byte_that_read_all_read_ahead() {
    #[derive(Debug, PartialEq, DekuRead)]
    struct Element {
        #[deku(count = "1")]
        bytes: Vec<u8>,
    }
    #[derive(Debug, PartialEq, DekuRead)]
    struct List {
        #[deku(read_all)]
        elements: Vec<Element>,
    }
    let elements = [1, 2, 3].map(|byte| Element { bytes: vec![byte] }).into();
    assert_eq!(
        List::from_bytes((&hex!("010203"), 0)).unwrap().1,
        List { elements }
    );
}

#[test]
fn a_vec_past_the_end_is_incomplete() {
    #[derive(Debug, DekuRead)]
    #[deku(endian = "big")]
    struct Skips {
        _count: u64,
        #[deku(seek_from_start = "12", count = "*_count as usize")]
        _bytes: Vec<u8>,
    }
    let input = hex!("07ffffffffffffff");
    let result = Skips::from_bytes((&input, 0));
    assert!(
        matches!(result, Err(DekuError::Incomplete(_))),
        "{result:?}"
    );
}

#[test]
fn a_huge_count_of_bytes_is_incomplete() {
    #[derive(Debug, DekuRead)]
    struct Bytes {
        _count: usize,
        #[deku(count = "*_count")]
        _values: Vec<u8>,
    }
    let result = Bytes::from_bytes((&[0xff; 9], 0));
    assert!(
        matches!(result, Err(DekuError::Incomplete(_))),
        "{result:?}"
    );
}
