//! A `count` from the input that no input can hold.
#![cfg(feature = "alloc")]

use deku::prelude::*;

#[test]
fn a_huge_count_is_incomplete() {
    #[derive(Debug, DekuRead)]
    struct Integers {
        _count: usize,
        #[deku(count = "*_count")]
        _values: Vec<u16>,
    }
    #[derive(Debug, DekuRead)]
    struct Element {
        _value: u8,
    }
    #[derive(Debug, DekuRead)]
    struct Elements {
        _count: usize,
        #[deku(count = "*_count")]
        _values: Vec<Element>,
    }
    let input = [0xff; 9];
    let errors = [
        Integers::from_bytes((&input, 0)).map(|_| ()),
        Elements::from_bytes((&input, 0)).map(|_| ()),
    ];
    for result in errors {
        assert!(
            matches!(result, Err(DekuError::Incomplete(_))),
            "{result:?}"
        );
    }
}

#[cfg(feature = "std")]
#[test]
fn a_huge_count_of_a_map_or_a_set_is_incomplete() {
    use std::collections::{HashMap, HashSet};

    #[derive(Debug, DekuRead)]
    struct Map {
        _count: usize,
        #[deku(count = "*_count")]
        _values: HashMap<u8, u8>,
    }
    #[derive(Debug, DekuRead)]
    struct Set {
        _count: usize,
        #[deku(count = "*_count")]
        _values: HashSet<u8>,
    }
    let input = [0xff; 9];
    let errors = [
        Map::from_bytes((&input, 0)).map(|_| ()),
        Set::from_bytes((&input, 0)).map(|_| ()),
    ];
    for result in errors {
        assert!(
            matches!(result, Err(DekuError::Incomplete(_))),
            "{result:?}"
        );
    }
}
