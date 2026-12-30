#![cfg(all(feature = "alloc", feature = "bits"))]

use deku::no_std_io::{Cursor, ErrorKind, Read, Result, Seek, SeekFrom, Write};
use deku::prelude::*;

#[test]
fn custom_writer_supports_multi_byte_buffers_via_write_all() {
    #[derive(Default)]
    struct WriterWithWriteAll(Vec<u8>);
    impl Write for WriterWithWriteAll {
        fn write(&mut self, buf: &[u8]) -> Result<usize> {
            if buf.len() > 1 {
                return Err(ErrorKind::InvalidInput.into());
            }
            self.0.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn write_all(&mut self, buf: &[u8]) -> Result<()> {
            for byte in buf {
                self.write(&[*byte])?;
            }
            Ok(())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    impl Seek for WriterWithWriteAll {
        fn seek(&mut self, _: SeekFrom) -> Result<u64> {
            Ok(self.0.len() as u64)
        }
    }

    #[derive(DekuWrite)]
    #[deku(endian = "big")]
    struct Packet {
        #[deku(bits = 6)]
        a: u8,
        #[deku(bits = 10)]
        b: u16,
    }
    let mut output = WriterWithWriteAll::default();
    let mut writer = Writer::new(&mut output);
    writer.write_bits_uint_msb0(1, 4).unwrap();
    let result = Packet { a: 1, b: 2 }.to_writer(&mut writer, ());
    let bits_written = writer.bits_written;
    let pending = writer.rest();
    eprintln!(
        "{result:?}, {bits_written} bits written, {pending:?} pending, bytes={:?}",
        output.0
    );
    assert_eq!(result, Ok(()));
    assert_eq!(output.0, [0x10, 0x40]);
    assert_eq!(bits_written, 16);
    assert_eq!(pending, [false, false, true, false]);
}

#[test]
fn custom_reader_supports_multi_byte_buffers_via_read_exact() {
    struct ReaderWithReadExact(Cursor<[u8; 4]>);
    impl Read for ReaderWithReadExact {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            if buf.len() > 1 {
                return Err(ErrorKind::InvalidInput.into());
            }
            self.0.read(buf)
        }
        fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
            for byte in buf {
                self.0.read_exact(std::slice::from_mut(byte))?;
            }
            Ok(())
        }
    }
    impl Seek for ReaderWithReadExact {
        fn seek(&mut self, pos: SeekFrom) -> Result<u64> {
            self.0.seek(pos)
        }
    }

    #[derive(Debug, DekuRead, PartialEq)]
    #[deku(endian = "big")]
    struct Packet {
        a: u16,
        b: u16,
    }
    let mut input = ReaderWithReadExact(Cursor::new([0x11, 0x22, 0x33, 0x44]));
    let result = Packet::from_reader((&mut input, 0));
    eprintln!("result={result:?}, position={}", input.0.position());
    assert_eq!(
        result,
        Ok((
            32,
            Packet {
                a: 0x1122,
                b: 0x3344
            }
        ))
    );
}
