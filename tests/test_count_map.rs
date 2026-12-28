//! A `map` whose input is not the type of its field.
#![cfg(feature = "alloc")]

use deku::prelude::*;

#[test]
fn a_map_chooses_the_element_that_a_count_reads() {
    #[derive(Debug, PartialEq, DekuRead)]
    struct Widened {
        #[deku(count = "2", map = "widen")]
        values: Vec<u16>,
    }
    fn widen(bytes: Vec<u8>) -> Result<Vec<u16>, DekuError> {
        Ok(bytes.into_iter().map(u16::from).collect())
    }
    assert_eq!(
        Widened::from_bytes((&[1, 2], 0)).unwrap().1,
        Widened { values: vec![1, 2] }
    );
}
