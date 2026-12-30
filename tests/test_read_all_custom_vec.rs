#![cfg(feature = "alloc")]

use deku::ctx::Limit;
use deku::no_std_io::{Read, Seek};
use deku::prelude::*;

struct Vec<T>(std::vec::Vec<T>);
impl<'a> DekuReader<'a, (Limit<u8, fn(&u8) -> bool>, ())> for Vec<u8> {
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        ctx: (Limit<u8, fn(&u8) -> bool>, ()),
    ) -> Result<Self, DekuError> {
        std::vec::Vec::from_reader_with_ctx(reader, ctx).map(Vec)
    }
}

#[test]
fn read_all_uses_the_type_read_impl() {
    #[derive(DekuRead)]
    struct Packet {
        #[deku(read_all)]
        payload: Vec<u8>,
    }
    assert_eq!(
        Packet::from_bytes((&[1, 2, 3], 0)).unwrap().1.payload.0,
        [1, 2, 3]
    );
}

#[cfg(feature = "std")]
#[test]
fn read_all_uses_bulk_io_for_standard_byte_vectors() {
    use deku::noseek::NoSeek;
    use std::vec::Vec;

    struct BulkReader(bool);

    impl Read for BulkReader {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("the standard byte vector should use read_to_end");
        }

        fn read_to_end(&mut self, output: &mut Vec<u8>) -> std::io::Result<usize> {
            self.0 = true;
            output.extend_from_slice(&[1, 2, 3]);
            Ok(3)
        }
    }

    #[derive(DekuRead)]
    struct Packet {
        #[deku(read_all)]
        payload: Vec<u8>,
    }

    let mut reader = NoSeek::new(BulkReader(false));
    let (bits_read, packet) = Packet::from_reader((&mut reader, 0)).unwrap();
    assert_eq!(packet.payload, [1, 2, 3]);
    assert_eq!(bits_read, 24);
    assert!(reader.get_ref().0);
}
