//! Record I/O request sizes on streams that satisfy each request in full.
use deku::no_std_io::{Read, Result, Write};
use deku::noseek::NoSeek;
use deku::prelude::{DekuContainerRead, DekuWriter, Writer};

struct RecordingReader<'a> {
    input: &'a [u8],
    requests: Vec<usize>,
}

impl Read for RecordingReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.requests.push(buf.len());
        self.input.read(buf)
    }
}

#[track_caller]
pub fn assert_read_requests<T: for<'a> DekuContainerRead<'a>>(
    input: &[u8],
    expected: &[usize],
) -> T {
    let mut reader = NoSeek::new(RecordingReader {
        input,
        requests: Vec::new(),
    });
    let (_, value) = T::from_reader((&mut reader, 0)).unwrap();
    assert_eq!(reader.get_ref().requests, expected);
    value
}

#[derive(Default)]
struct RecordingWriter {
    requests: Vec<usize>,
}

impl Write for RecordingWriter {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        self.requests.push(buf.len());
        Ok(buf.len())
    }

    // The default implementation skips empty buffers, hiding empty requests.
    fn write_all(&mut self, buf: &[u8]) -> Result<()> {
        self.requests.push(buf.len());
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

#[track_caller]
pub fn assert_write_requests(value: &impl DekuWriter, expected: &[usize]) {
    let mut output = NoSeek::new(RecordingWriter::default());
    let mut writer = Writer::new(&mut output);
    value.to_writer(&mut writer, ()).unwrap();
    assert_eq!(writer.bits_written, expected.iter().sum::<usize>() * 8);
    writer.finalize().unwrap();
    assert_eq!(output.get_ref().requests, expected);
}
