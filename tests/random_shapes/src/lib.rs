//! Compares random deku types with and without batched reads and writes.
//!
//! `generate.py` writes the types, and `run.sh` builds and runs them. For each
//! input, the checks are:
//!
//! - `Fast` and `Slow` read the same value, or fail with the same error.
//! - They write the same bytes, or fail with the same error.
//! - A value that was read can be written, and then reads back as the same value.
//! - No read or write panics.

use std::cell::RefCell;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};

use deku::ctx::{BitSize, Endian};
use deku::no_std_io::{self, Cursor, ErrorKind, Read, Seek, SeekFrom};
use deku::noseek::NoSeek;
use deku::prelude::*;

/// The SplitMix64 generator, which gives the same values for the same seed.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    pub fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// A value of `bits` bits, or one time in 40 a value that can be too wide.
    pub fn unsigned(&mut self, bits: u32) -> u128 {
        let value = (u128::from(self.next()) << 64) | u128::from(self.next());
        match self.below(40) {
            0 => value,
            1 => 0,
            _ => value >> (128 - bits),
        }
    }

    /// As `unsigned`, for a signed value.
    pub fn signed(&mut self, bits: u32) -> i128 {
        let value = ((u128::from(self.next()) << 64) | u128::from(self.next())) as i128;
        match self.below(40) {
            0 => value,
            _ => value >> (128 - bits),
        }
    }
}

pub trait Random {
    fn random(random: &mut Rng) -> Self;
}

/// What the checks need from a type.
pub trait Checked:
    Random
    + Debug
    + DekuContainerWrite
    + DekuWriter<()>
    + for<'a> DekuReader<'a, ()>
    + for<'a> DekuContainerRead<'a>
{
}

impl<T> Checked for T where
    T: Random
        + Debug
        + DekuContainerWrite
        + DekuWriter<()>
        + for<'a> DekuReader<'a, ()>
        + for<'a> DekuContainerRead<'a>
{
}

pub struct Shape {
    pub name: &'static str,
    /// Whether a value that was read must read back after a write.
    pub round_trips: bool,
    pub max_bytes: usize,
}

/// A stream that gives at most `step` bytes for each read, and that fails
/// where its bytes end if it is `broken`.
struct Pieces<'a> {
    inner: Cursor<&'a [u8]>,
    step: usize,
    broken: bool,
}

impl Read for Pieces<'_> {
    fn read(&mut self, buf: &mut [u8]) -> no_std_io::Result<usize> {
        let len = buf.len().min(self.step);
        let read = self.inner.read(&mut buf[..len])?;
        if read == 0 && len != 0 && self.broken {
            return Err(ErrorKind::ConnectionReset.into());
        }
        Ok(read)
    }
}

impl Seek for Pieces<'_> {
    fn seek(&mut self, position: SeekFrom) -> no_std_io::Result<u64> {
        self.inner.seek(position)
    }
}

thread_local! {
    static PANIC_LOCATION: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The seed and the number of inputs from the command line. It also makes a
/// panic keep its location for the report.
pub fn arguments() -> (u64, usize) {
    std::panic::set_hook(Box::new(|info| {
        let location = info.location().map(ToString::to_string);
        PANIC_LOCATION.with(|slot| *slot.borrow_mut() = location.unwrap_or_default());
    }));
    let mut arguments = std::env::args().skip(1);
    let inputs = arguments.next().and_then(|text| text.parse().ok());
    let seed = arguments.next().and_then(|text| text.parse().ok());
    (
        seed.expect("the second argument is the seed"),
        inputs.expect("the first argument is the number of inputs"),
    )
}

/// The debug text of the result of `run`, or of its panic, with the names of
/// the two types made the same.
///
/// A run reports the bits of the whole run in `Incomplete`, so the size is left
/// out. Its overflow message also drops the word "bit".
fn outcome<T: Debug>(run: impl FnOnce() -> T) -> String {
    let text = match catch_unwind(AssertUnwindSafe(run)) {
        Ok(value) => format!("{value:?}"),
        Err(_) => format!(
            "PANIC at {}",
            PANIC_LOCATION.with(|slot| slot.borrow().clone())
        ),
    };
    let text = text
        .replace("Slow", "Fast")
        .replace("larger than bit requested", "larger than requested");
    match text.find("Incomplete(NeedSize") {
        Some(at) => format!("{}Incomplete", &text[..at]),
        None => text,
    }
}

/// The value read after `offset` bits, and the bits read.
fn read_after<T, R>(stream: R, offset: usize) -> Result<(T, usize), DekuError>
where
    T: for<'a> DekuReader<'a, ()>,
    R: Read + Seek,
{
    let mut reader = Reader::new(stream);
    if offset > 0 {
        u8::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(offset)))?;
    }
    let value = T::from_reader_with_ctx(&mut reader, ())?;
    Ok((value, reader.bits_read))
}

/// The bytes written after `offset` zero bits.
fn write_after<T: DekuWriter<()>>(value: &T, offset: usize) -> Result<Vec<u8>, DekuError> {
    let mut out = Cursor::new(Vec::new());
    let mut writer = Writer::new(&mut out);
    if offset > 0 {
        0u8.to_writer(&mut writer, (Endian::Big, BitSize(offset)))?;
    }
    value.to_writer(&mut writer, ())?;
    writer.finalize()?;
    Ok(out.into_inner())
}

fn write_to_slice<T: DekuContainerWrite>(value: &T, len: usize) -> Result<Vec<u8>, DekuError> {
    let mut buffer = vec![0xa5; len];
    value.to_slice(&mut buffer)?;
    Ok(buffer)
}

/// Prints the first finding of each kind for one shape.
struct Report {
    name: &'static str,
    kinds: Vec<&'static str>,
}

impl Report {
    fn add(&mut self, kind: &'static str, detail: String) {
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
            println!(
                "FOUND {kind} {}\n    {}",
                self.name,
                detail.replace('\n', "\n    ")
            );
        }
    }

    fn compare_reads(&mut self, kind: &'static str, fast: String, slow: String, input: &str) {
        if fast.starts_with("PANIC") || slow.starts_with("PANIC") {
            self.add("read-panic", format!("fast {fast}\nslow {slow}\n{input}"));
            return;
        }
        // A run reads all of its bits before it checks a field, so on short
        // input it can report the end where the field reports its own error.
        let short = fast.starts_with("Err(Incomplete") || fast.starts_with("Err(Io(");
        if fast != slow && !(short && slow.starts_with("Err(")) {
            self.add(kind, format!("fast {fast}\nslow {slow}\n{input}"));
        }
    }

    fn compare_writes<F: Checked, S: Checked>(
        &mut self,
        (fast, slow): (&F, &S),
        offset: usize,
        len: usize,
    ) {
        let results = [
            (
                "write",
                outcome(|| write_after(fast, offset)),
                outcome(|| write_after(slow, offset)),
            ),
            (
                "to_slice",
                outcome(|| write_to_slice(fast, len)),
                outcome(|| write_to_slice(slow, len)),
            ),
            #[cfg(feature = "bits")]
            (
                "to_bits",
                outcome(|| fast.to_bits().map(|bits| bits.to_string())),
                outcome(|| slow.to_bits().map(|bits| bits.to_string())),
            ),
        ];
        for (kind, fast_result, slow_result) in results {
            let detail = format!("fast {fast_result}\nslow {slow_result}\nvalue {fast:?}");
            if fast_result.starts_with("PANIC") || slow_result.starts_with("PANIC") {
                self.add("write-panic", detail);
                continue;
            }
            // A run checks its fields before it writes, so where the output is
            // too small it can report a field first.
            let both_fail = fast_result.starts_with("Err(") && slow_result.starts_with("Err(");
            let no_room = fast_result.contains("Io(") || slow_result.contains("Io(");
            if fast_result != slow_result && !(both_fail && no_room) {
                self.add(kind, detail);
            }
        }
    }

    /// Checks that a value that was read can be written and reads back.
    fn check_round_trip<T: Checked>(&mut self, value: &T, offset: usize, input: &str) {
        match write_after(value, offset) {
            Ok(written) => {
                let before = outcome(|| Ok::<_, DekuError>(value));
                let again = outcome(|| {
                    read_after::<T, _>(Cursor::new(&written), offset).map(|(value, _)| value)
                });
                if before != again {
                    let detail =
                        format!("read  {before}\nagain {again}\n{input}\nwrote {written:02x?}");
                    self.add("round-trip", detail);
                }
            }
            Err(error) => self.add("read-not-writable", format!("{error}\n{value:?}\n{input}")),
        }
    }
}

/// Input bytes: a value that was written or random bytes, often damaged.
fn input_bytes(random: &mut Rng, written: Option<Vec<u8>>, max_bytes: usize) -> Vec<u8> {
    let mut data = match written {
        Some(written) if random.below(3) != 0 => written,
        _ => (0..random.below(max_bytes + 3))
            .map(|_| random.next() as u8)
            .collect(),
    };
    match random.below(6) {
        0 => data.truncate(random.below(data.len() + 1)),
        1 if !data.is_empty() => {
            let at = random.below(data.len());
            data[at] ^= 1 << random.below(8);
        }
        2 => data.extend([0xff, 0x5a, 0x00]),
        _ => {}
    }
    data
}

/// Checks one shape with `inputs` values and inputs.
pub fn check<F: Checked, S: Checked>(shape: Shape, seed: u64, inputs: usize) {
    let mut random = Rng(seed);
    let mut report = Report {
        name: shape.name,
        kinds: Vec::new(),
    };
    let mut reads = 0;
    for _ in 0..inputs {
        let offset = if random.bool() { 0 } else { random.below(8) };
        let same_values = random.clone();
        let fast = F::random(&mut random);
        let slow = S::random(&mut same_values.clone());
        report.compare_writes((&fast, &slow), offset, random.below(24));

        let written = catch_unwind(AssertUnwindSafe(|| write_after(&slow, offset).ok()));
        let data = input_bytes(&mut random, written.ok().flatten(), shape.max_bytes);
        let input = format!("input {data:02x?} after {offset} bits");
        let (step, broken) = (1 + random.below(4), random.bool());
        let pieces = || Pieces {
            inner: Cursor::new(&data),
            step,
            broken,
        };
        report.compare_reads(
            "read",
            outcome(|| read_after::<F, _>(Cursor::new(&data), offset)),
            outcome(|| read_after::<S, _>(Cursor::new(&data), offset)),
            &input,
        );
        report.compare_reads(
            "from_bytes",
            outcome(|| F::from_bytes((&data, offset))),
            outcome(|| S::from_bytes((&data, offset))),
            &input,
        );
        report.compare_reads(
            "read-in-pieces",
            outcome(|| read_after::<F, _>(pieces(), offset)),
            outcome(|| read_after::<S, _>(pieces(), offset)),
            &input,
        );
        report.compare_reads(
            "read-without-seek",
            outcome(|| read_after::<F, _>(NoSeek::new(&data[..]), offset)),
            outcome(|| read_after::<S, _>(NoSeek::new(&data[..]), offset)),
            &input,
        );

        let values = catch_unwind(AssertUnwindSafe(|| {
            let fast = read_after::<F, _>(Cursor::new(&data), offset).ok()?.0;
            let slow = read_after::<S, _>(Cursor::new(&data), offset).ok()?.0;
            Some((fast, slow))
        }));
        if let Ok(Some((fast, slow))) = values {
            reads += 1;
            report.compare_writes((&fast, &slow), offset, random.below(24));
            if shape.round_trips {
                report.check_round_trip(&fast, offset, &input);
                report.check_round_trip(&slow, offset, &input);
            }
        }
    }
    println!("CHECKED {} good-reads {reads}", shape.name);
}
