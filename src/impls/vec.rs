use core::mem;

use no_std_io::io::{Read, Seek, SeekFrom, Write};

use alloc::vec::Vec;

use crate::error::NeedSize;
use crate::impls::initial_capacity;
use crate::reader::{Leftover, Reader};
use crate::writer::Writer;
use crate::{DekuError, DekuWriter};
use crate::{DekuReader, ctx::*};

impl DekuReader<'_, ReadExact> for Vec<u8> {
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        exact: ReadExact,
    ) -> Result<Self, DekuError>
    where
        Self: Sized,
    {
        Self::from_reader_with_ctx(reader, (exact, Order::default()))
    }
}

impl DekuReader<'_, (ReadExact, Order)> for Vec<u8> {
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        (exact, order): (ReadExact, Order),
    ) -> Result<Self, DekuError>
    where
        Self: Sized,
    {
        // Check remaining bytes via the inner reader before allocating,
        // so a bogus count from untrusted input doesn't cause a huge
        // allocation that will immediately fail on read.
        let inner = reader.as_mut();
        let pos = inner
            .stream_position()
            .map_err(|e| DekuError::Io(e.kind()))?;
        let end = inner
            .seek(SeekFrom::End(0))
            .map_err(|e| DekuError::Io(e.kind()))?;
        inner
            .seek(SeekFrom::Start(pos))
            .map_err(|e| DekuError::Io(e.kind()))?;

        // A seek can go past the end. A byte that `try_end` read ahead is no
        // longer in the inner reader.
        let read_ahead = u64::from(matches!(reader.leftover, Some(Leftover::Byte(_))));
        if end.saturating_sub(pos) + read_ahead < exact.0 as u64 {
            return Err(DekuError::Incomplete(NeedSize::new(
                exact.0.saturating_mul(8),
            )));
        }

        let mut bytes = alloc::vec![0x00; exact.0];
        let _ = reader.read_bytes(exact.0, &mut bytes, order)?;
        Ok(bytes)
    }
}

/// The read of a `count` of a primitive of `N` bytes, without bits or a byte
/// left over from an earlier read: one read of whole elements per chunk of
/// [`COUNT_CHUNK_BYTES`], in place of one read per element.
fn read_count_of_primitive<T, const N: usize, R: Read + Seek>(
    reader: &mut Reader<R>,
    count: usize,
    from_bytes: impl Fn([u8; N]) -> T,
) -> Result<Vec<T>, DekuError> {
    let mut values = Vec::with_capacity(initial_capacity::<T>(count));
    let mut buf = [0u8; COUNT_CHUNK_BYTES];
    while values.len() < count {
        let elements = (count - values.len()).min(COUNT_CHUNK_BYTES / N);
        let bytes = &mut buf[..elements * N];
        if let Err(e) = reader.as_mut().read_exact(bytes) {
            // As the read of the element that ran short reports it.
            if e.kind() == no_std_io::io::ErrorKind::UnexpectedEof {
                return Err(DekuError::Incomplete(NeedSize::new(N * 8)));
            }
            return Err(DekuError::Io(e.kind()));
        }
        reader.bits_read += bytes.len() * 8;
        values.extend(
            bytes
                .as_chunks::<N>()
                .0
                .iter()
                .map(|chunk| from_bytes(*chunk)),
        );
    }
    Ok(values)
}

/// The bytes that [`read_count_of_primitive`] reads at once.
const COUNT_CHUNK_BYTES: usize = 256;

macro_rules! ImplReadExactPrimitive {
    ($($typ:ty),* $(,)?) => {$(
        impl DekuReader<'_, (ReadExact, Endian)> for Vec<$typ> {
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (exact, endian): (ReadExact, Endian),
            ) -> Result<Self, DekuError> {
                // Bits or a byte from an earlier read wait in the reader, which
                // the read of each element takes first.
                if reader.leftover.is_some() {
                    return Self::from_reader_with_ctx(
                        reader,
                        (Limit::<$typ, fn(&$typ) -> bool>::new_count(exact.0), endian),
                    );
                }
                const N: usize = core::mem::size_of::<$typ>();
                if endian.is_le() {
                    read_count_of_primitive::<$typ, N, R>(reader, exact.0, <$typ>::from_le_bytes)
                } else {
                    read_count_of_primitive::<$typ, N, R>(reader, exact.0, <$typ>::from_be_bytes)
                }
            }
        }
    )*};
}

ImplReadExactPrimitive!(u16, u32, u64, u128, i8, i16, i32, i64, i128, f32, f64);

impl DekuReader<'_, ReadToEnd> for Vec<u8> {
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        _: ReadToEnd,
    ) -> Result<Self, DekuError>
    where
        Self: Sized,
    {
        // Bits or a byte from an earlier read wait in the reader, which the
        // read of each byte takes first.
        if reader.leftover.is_some() {
            return reader_vec_to_end(reader, None, ());
        }

        let mut bytes = Vec::new();
        let result = reader.as_mut().read_to_end(&mut bytes);
        reader.bits_read += bytes.len() * 8;
        // Match try_end: EOF between complete bytes ends the collection.
        if let Err(e) = result
            && e.kind() != no_std_io::io::ErrorKind::UnexpectedEof
        {
            return Err(DekuError::Io(e.kind()));
        }
        Ok(bytes)
    }
}

/// Read `T`s into a vec until a given predicate returns true
/// * `capacity` - an optional capacity to pre-allocate the vector with
/// * `ctx` - The context required by `T`. It will be passed to every `T` when constructing.
/// * `predicate` - the predicate that decides when to stop reading `T`s
///   The predicate takes two parameters: the number of bits that have been read so far,
///   and a borrow of the latest value to have been read. It should return `true` if reading
///   should now stop, and `false` otherwise
fn reader_vec_with_predicate<'a, T, Ctx, Predicate, R: Read + Seek>(
    reader: &mut Reader<R>,
    capacity: Option<usize>,
    ctx: Ctx,
    mut predicate: Predicate,
) -> Result<Vec<T>, DekuError>
where
    T: DekuReader<'a, Ctx>,
    Ctx: Copy,
    Predicate: FnMut(usize, &T) -> bool,
{
    // ZST detected, return empty vec
    if mem::size_of::<T>() == 0 {
        return Ok(Vec::new());
    }

    let mut res = Vec::with_capacity(initial_capacity::<T>(capacity.unwrap_or(0)));

    let start_read = reader.bits_read;

    loop {
        let val = <T>::from_reader_with_ctx(reader, ctx)?;
        res.push(val);

        // This unwrap is safe as we are pushing to the vec immediately before it,
        // so there will always be a last element
        if predicate(reader.bits_read - start_read, res.last().unwrap()) {
            break;
        }
    }

    Ok(res)
}

fn reader_vec_to_end<'a, T, Ctx, R: Read + Seek>(
    reader: &mut crate::reader::Reader<R>,
    capacity: Option<usize>,
    ctx: Ctx,
) -> Result<Vec<T>, DekuError>
where
    T: DekuReader<'a, Ctx>,
    Ctx: Copy,
{
    // ZST detected, return empty vec
    if mem::size_of::<T>() == 0 {
        return Ok(Vec::new());
    }

    let mut res = Vec::with_capacity(initial_capacity::<T>(capacity.unwrap_or(0)));
    loop {
        if reader.try_end()? {
            break;
        }
        let val = <T>::from_reader_with_ctx(reader, ctx)?;
        res.push(val);
    }

    Ok(res)
}

impl<'a, T, Ctx, Predicate> DekuReader<'a, (Limit<T, Predicate>, Ctx)> for Vec<T>
where
    T: DekuReader<'a, Ctx>,
    Ctx: Copy,
    Predicate: FnMut(&T) -> bool,
{
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        (limit, inner_ctx): (Limit<T, Predicate>, Ctx),
    ) -> Result<Self, DekuError>
    where
        Self: Sized,
    {
        match limit {
            // Read a given count of elements
            Limit::Count(mut count) => {
                // Handle the trivial case of reading an empty vector
                if count == 0 {
                    return Ok(Vec::new());
                }

                // Otherwise, read until we have read `count` elements
                reader_vec_with_predicate(reader, Some(count), inner_ctx, move |_, _| {
                    count -= 1;
                    count == 0
                })
            }

            // Read until a given predicate returns true
            Limit::Until(mut predicate, _) => {
                reader_vec_with_predicate(reader, None, inner_ctx, move |_, value| predicate(value))
            }

            // Read until a given quantity of bits have been read
            Limit::BitSize(size) => {
                let bit_size = size.0;

                // Handle the trivial case of reading an empty vector
                if bit_size == 0 {
                    return Ok(Vec::new());
                }

                reader_vec_with_predicate(reader, None, inner_ctx, move |read_bits, _| {
                    read_bits == bit_size
                })
            }

            // Read until a given quantity of bytes have been read
            Limit::ByteSize(size) => {
                let bit_size = size.0 * 8;

                // Handle the trivial case of reading an empty vector
                if bit_size == 0 {
                    return Ok(Vec::new());
                }

                reader_vec_with_predicate(reader, None, inner_ctx, move |read_bits, _| {
                    read_bits == bit_size
                })
            }

            Limit::End => reader_vec_to_end(reader, None, inner_ctx),
        }
    }
}

impl<'a, T: DekuReader<'a>, Predicate: FnMut(&T) -> bool> DekuReader<'a, Limit<T, Predicate>>
    for Vec<T>
{
    /// Read `T`s until the given limit from input for types which don't require context.
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        limit: Limit<T, Predicate>,
    ) -> Result<Self, DekuError>
    where
        Self: Sized,
    {
        Vec::from_reader_with_ctx(reader, (limit, ()))
    }
}

impl<T: DekuWriter<Ctx>, Ctx: Copy> DekuWriter<Ctx> for Vec<T> {
    /// Write all `T`s in a `Vec` to bits.
    /// * **inner_ctx** - The context required by `T`.
    /// # Examples
    /// ```rust
    /// # use deku::{ctx::Endian, DekuWriter};
    /// # use deku::writer::Writer;
    /// # #[cfg(feature = "bits")]
    /// # use deku::bitvec::{Msb0, bitvec};
    /// # #[cfg(feature = "std")]
    /// # use std::io::Cursor;
    ///
    /// # #[cfg(feature = "std")]
    /// # fn main() {
    /// let data = vec![1u8];
    /// let mut out_buf = vec![];
    /// let mut cursor = Cursor::new(&mut out_buf);
    /// let mut writer = Writer::new(&mut cursor);
    /// data.to_writer(&mut writer, Endian::Big).unwrap();
    /// assert_eq!(data, out_buf.to_vec());
    /// # }
    ///
    /// # #[cfg(not(feature = "std"))]
    /// # fn main() {}
    /// ```
    fn to_writer<W: Write + Seek>(
        &self,
        writer: &mut Writer<W>,
        inner_ctx: Ctx,
    ) -> Result<(), DekuError> {
        for v in self {
            v.to_writer(writer, inner_ctx)?;
        }
        Ok(())
    }
}

#[cfg(feature = "std")]
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
mod tests {
    #[cfg(feature = "bits")]
    use crate::bitvec::{BitSlice, Msb0, bits};
    use rstest::rstest;
    use std::io::{Cursor, ErrorKind};

    use crate::noseek::NoSeek;
    use crate::reader::Reader;

    use super::*;

    struct ErrorReader(ErrorKind);

    impl no_std_io::io::Read for ErrorReader {
        fn read(&mut self, _buf: &mut [u8]) -> no_std_io::io::Result<usize> {
            Err(self.0.into())
        }
    }

    impl no_std_io::io::Seek for ErrorReader {
        fn seek(&mut self, _pos: no_std_io::io::SeekFrom) -> no_std_io::io::Result<u64> {
            Ok(0)
        }
    }

    #[test]
    fn read_all_propagates_errors_from_end_probe() {
        let mut reader = Reader::new(ErrorReader(ErrorKind::Other));
        let limit = Limit::<u8, fn(&u8) -> bool>::end();

        let result = Vec::<u8>::from_reader_with_ctx(&mut reader, (limit, ()));

        assert_eq!(
            result,
            Err(crate::DekuError::Io(no_std_io::io::ErrorKind::Other))
        );
    }

    #[test]
    fn read_to_end_propagates_errors() {
        let mut reader = Reader::new(ErrorReader(ErrorKind::Other));

        let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadToEnd);

        assert_eq!(
            result,
            Err(crate::DekuError::Io(no_std_io::io::ErrorKind::Other))
        );
    }

    #[test]
    fn read_to_end_accepts_explicit_eof_between_bytes() {
        for input in [&[][..], &[0xaa, 0xbb]] {
            let stream = input.chain(ErrorReader(ErrorKind::UnexpectedEof));
            let mut reader = Reader::new(NoSeek::new(stream));

            let bytes = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadToEnd).unwrap();

            assert_eq!(bytes, input);
            assert_eq!(reader.bits_read, input.len() * 8);
            assert_eq!(
                reader.as_mut().stream_position().unwrap(),
                input.len() as u64
            );
        }
    }

    #[test]
    fn read_to_end_keeps_bits_read_after_partial_error() {
        let stream = [0xaa].as_slice().chain(ErrorReader(ErrorKind::Other));
        let mut reader = Reader::new(NoSeek::new(stream));

        let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadToEnd);

        assert_eq!(result, Err(DekuError::Io(ErrorKind::Other)));
        assert_eq!(reader.bits_read, 8);
        assert_eq!(reader.as_mut().stream_position().unwrap(), 1);
    }

    /// What a reader holds before the read to the end.
    #[derive(Debug, Clone, Copy)]
    enum Before {
        Nothing,
        /// The byte that `try_end` keeps.
        ProbedByte,
        /// The bits that a read of fewer bits than a byte leaves.
        #[cfg(feature = "bits")]
        Bits(usize),
    }

    /// The bytes, error and bits read of a read to the end after `before`.
    fn read_to_end_after<Ctx>(
        input: &[u8],
        before: Before,
        ctx: Ctx,
    ) -> (Result<Vec<u8>, crate::DekuError>, usize)
    where
        Vec<u8>: for<'a> DekuReader<'a, Ctx>,
    {
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        match before {
            Before::Nothing => {}
            Before::ProbedByte => {
                let _ = reader.try_end().unwrap();
            }
            #[cfg(feature = "bits")]
            Before::Bits(bits) => {
                let _ = reader.read_bits(bits, Order::Msb0).unwrap();
            }
        }
        let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ctx);
        (result, reader.bits_read)
    }

    /// `ReadToEnd` reads what a read of each byte up to the end reads, for each
    /// length of input up to 16 bytes and each state the reader can be in.
    #[test]
    fn read_to_end_reads_as_a_read_of_each_byte() {
        let befores = [Before::Nothing, Before::ProbedByte].into_iter();
        #[cfg(feature = "bits")]
        let befores = befores.chain((1..8).map(Before::Bits));
        let befores: Vec<Before> = befores.collect();
        for length in 0..=16u8 {
            let input: Vec<u8> = (0..length).map(|i| i.wrapping_mul(37) ^ 0xa5).collect();
            for &before in &befores {
                // Each state but `Nothing` reads from the input first.
                if input.is_empty() && !matches!(before, Before::Nothing) {
                    continue;
                }
                let each_byte =
                    read_to_end_after(&input, before, (Limit::<u8, fn(&u8) -> bool>::end(), ()));
                let to_end = read_to_end_after(&input, before, ReadToEnd);
                assert_eq!(to_end, each_byte, "{length} bytes after {before:?}");
            }
        }
    }

    /// The values, error and bits read of a `T` read through `ctx` after
    /// `before`.
    fn read_after<'a, T, Ctx>(
        input: &[u8],
        before: Before,
        ctx: Ctx,
    ) -> (Result<T, crate::DekuError>, usize)
    where
        T: DekuReader<'a, Ctx>,
    {
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        match before {
            Before::Nothing => {}
            Before::ProbedByte => {
                let _ = reader.try_end().unwrap();
            }
            #[cfg(feature = "bits")]
            Before::Bits(bits) => {
                let _ = reader.read_bits(bits, Order::Msb0).unwrap();
            }
        }
        let result = T::from_reader_with_ctx(&mut reader, ctx);
        (result, reader.bits_read)
    }

    /// A `count` of a primitive read through `ReadExact` gives what a read of
    /// each element gives: the values and bits read, or the same error where the
    /// input runs short. The counts cross the chunk of the bulk read.
    macro_rules! read_exact_matches_each_element {
        ($name:ident, $typ:ty) => {
            #[test]
            fn $name() {
                const N: usize = core::mem::size_of::<$typ>();
                let input: Vec<u8> = (0..(COUNT_CHUNK_BYTES * 3) as u32)
                    .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
                    .collect();
                let befores = [Before::Nothing, Before::ProbedByte].into_iter();
                #[cfg(feature = "bits")]
                let befores = befores.chain([Before::Bits(3)]);
                let befores: Vec<Before> = befores.collect();
                let most = (input.len() - 1) / N;
                let counts = [0, 1, 2, COUNT_CHUNK_BYTES / N - 1, COUNT_CHUNK_BYTES / N]
                    .into_iter()
                    .chain([COUNT_CHUNK_BYTES / N + 1, most, most + 1, most + 5]);
                for count in counts {
                    for &before in &befores {
                        for endian in [Endian::Little, Endian::Big] {
                            let each = read_after::<Vec<$typ>, _>(
                                &input,
                                before,
                                (Limit::<$typ, fn(&$typ) -> bool>::new_count(count), endian),
                            );
                            let bulk = read_after::<Vec<$typ>, _>(
                                &input,
                                before,
                                (ReadExact(count), endian),
                            );
                            let context = format!("{count} after {before:?}, {endian:?}");
                            match (&bulk, &each) {
                                ((Ok(bulk_values), _), (Ok(each_values), _)) => {
                                    let bytes = |values: &Vec<$typ>| -> Vec<u8> {
                                        values.iter().flat_map(|v| v.to_le_bytes()).collect()
                                    };
                                    assert_eq!(bytes(bulk_values), bytes(each_values), "{context}");
                                    assert_eq!(bulk.1, each.1, "{context}");
                                }
                                ((Err(bulk_error), _), (Err(each_error), _)) => {
                                    assert_eq!(bulk_error, each_error, "{context}");
                                }
                                _ => panic!("one read failed and one did not: {context}"),
                            }
                        }
                    }
                }
            }
        };
    }

    read_exact_matches_each_element!(read_exact_u16_matches_each_element, u16);
    read_exact_matches_each_element!(read_exact_u32_matches_each_element, u32);
    read_exact_matches_each_element!(read_exact_u64_matches_each_element, u64);
    read_exact_matches_each_element!(read_exact_u128_matches_each_element, u128);
    read_exact_matches_each_element!(read_exact_i8_matches_each_element, i8);
    read_exact_matches_each_element!(read_exact_i16_matches_each_element, i16);
    read_exact_matches_each_element!(read_exact_f32_matches_each_element, f32);
    read_exact_matches_each_element!(read_exact_f64_matches_each_element, f64);

    #[cfg(feature = "bits")]
    #[rstest(input, limit, expected, expected_rest_bits, expected_rest_bytes,
        case::count_0([0xAA].as_ref(), 0.into(), vec![], bits![u8, Msb0;], &[0xaa]),
        case::count_1([0xAA, 0xBB].as_ref(), 1.into(), vec![0xAA], bits![u8, Msb0;], &[0xbb]),
        case::count_2([0xAA, 0xBB, 0xCC].as_ref(), 2.into(), vec![0xAA, 0xBB], bits![u8, Msb0;], &[0xcc]),
        case::until_null([0xAA, 0, 0xBB].as_ref(), (|v: &u8| *v == 0u8).into(), vec![0xAA, 0], bits![u8, Msb0;], &[0xbb]),
        case::until_bits([0xAA, 0xBB].as_ref(), BitSize(8).into(), vec![0xAA], bits![u8, Msb0;], &[0xbb]),
    )]
    fn test_vec_reader_no_ctx<Predicate: FnMut(&u8) -> bool>(
        mut input: &[u8],
        limit: Limit<u8, Predicate>,
        expected: Vec<u8>,
        expected_rest_bits: &BitSlice<u8, Msb0>,
        expected_rest_bytes: &[u8],
    ) {
        let mut cursor = Cursor::new(&mut input);
        let mut reader = Reader::new(&mut cursor);
        let res_read = Vec::<u8>::from_reader_with_ctx(&mut reader, limit).unwrap();
        assert_eq!(expected, res_read);
        assert_eq!(
            reader.rest(),
            expected_rest_bits.iter().by_vals().collect::<Vec<bool>>()
        );
        let mut buf = vec![];
        cursor.read_to_end(&mut buf).unwrap();
        assert_eq!(expected_rest_bytes, buf);
    }

    #[cfg(all(feature = "bits", feature = "descriptive-errors"))]
    #[rstest(input, endian, bit_size, limit, expected, expected_rest_bits, expected_rest_bytes,
        case::count_0([0xAA].as_ref(), Endian::Little, Some(8), 0.into(), vec![], bits![u8, Msb0;], &[0xaa]),
        case::count_1([0xAA, 0xBB].as_ref(), Endian::Little, Some(8), 1.into(), vec![0xAA], bits![u8, Msb0;], &[0xbb]),
        case::count_2([0xAA, 0xBB, 0xCC].as_ref(), Endian::Little, Some(8), 2.into(), vec![0xAA, 0xBB], bits![u8, Msb0;], &[0xcc]),
        case::until_null([0xAA, 0, 0xBB].as_ref(), Endian::Little, None, (|v: &u8| *v == 0u8).into(), vec![0xAA, 0], bits![u8, Msb0;], &[0xbb]),
        case::until_bits([0xAA, 0xBB].as_ref(), Endian::Little, None, BitSize(8).into(), vec![0xAA], bits![u8, Msb0;], &[0xbb]),
        case::end([0xAA, 0xBB].as_ref(), Endian::Little, None, Limit::end(), vec![0xaa, 0xbb], bits![u8, Msb0;], &[]),
        case::end_bitsize([0xf0, 0xf0].as_ref(), Endian::Little, Some(4), Limit::end(), vec![0xf, 0x0, 0x0f, 0x0], bits![u8, Msb0;], &[]),
        case::bits_6([0b0110_1001, 0b1110_1001].as_ref(), Endian::Little, Some(6), 2.into(), vec![0b00_011010, 0b00_011110], bits![u8, Msb0; 1, 0, 0, 1], &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 8 bits cannot hold 9 bits\")")]
        case::not_enough_data([].as_ref(), Endian::Little, Some(9), 1.into(), vec![], bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 8 bits cannot hold 9 bits\")")]
        case::not_enough_data([0xAA].as_ref(), Endian::Little, Some(9), 1.into(), vec![], bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 8 })")]
        case::not_enough_data([0xAA].as_ref(), Endian::Little, Some(8), 2.into(), vec![], bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 8 })")]
        case::not_enough_data_until([0xAA].as_ref(), Endian::Little, Some(8), (|_: &u8| false).into(), vec![], bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 8 })")]
        case::not_enough_data_bits([0xAA].as_ref(), Endian::Little, Some(8), (BitSize(16)).into(), vec![], bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 8 bits cannot hold 9 bits\")")]
        case::too_much_data([0xAA, 0xBB].as_ref(), Endian::Little, Some(9), 1.into(), vec![], bits![u8, Msb0;], &[]),
    )]
    fn test_vec_reader<Predicate: FnMut(&u8) -> bool>(
        input: &[u8],
        endian: Endian,
        bit_size: Option<usize>,
        limit: Limit<u8, Predicate>,
        expected: Vec<u8>,
        expected_rest_bits: &BitSlice<u8, Msb0>,
        expected_rest_bytes: &[u8],
    ) {
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let res_read = match bit_size {
            Some(bit_size) => {
                Vec::<u8>::from_reader_with_ctx(&mut reader, (limit, (endian, BitSize(bit_size))))
                    .unwrap()
            }
            None => Vec::<u8>::from_reader_with_ctx(&mut reader, (limit, (endian))).unwrap(),
        };
        assert_eq!(expected, res_read);
        assert_eq!(
            reader.rest(),
            expected_rest_bits.iter().by_vals().collect::<Vec<bool>>()
        );
        let mut buf = vec![];
        cursor.read_to_end(&mut buf).unwrap();
        assert_eq!(expected_rest_bytes, buf);
    }

    #[cfg(feature = "alloc")]
    #[rstest(input, endian, expected,
        case::normal(vec![0xAABB, 0xCCDD], Endian::Little, vec![0xBB, 0xAA, 0xDD, 0xCC]),
    )]
    fn test_vec_write(input: Vec<u16>, endian: Endian, expected: Vec<u8>) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        input.to_writer(&mut writer, endian).unwrap();
        assert_eq!(expected, writer.inner.into_inner());
    }

    // Note: These tests also exist in boxed.rs
    #[cfg(feature = "bits")]
    #[rstest(input, endian, bit_size, limit, expected, expected_rest_bits, expected_rest_bytes, expected_write,
        case::normal_le([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(16), 2.into(), vec![0xBBAA, 0xDDCC], bits![u8, Msb0;], &[], vec![0xAA, 0xBB, 0xCC, 0xDD]),
        case::normal_be([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Big, Some(16), 2.into(), vec![0xAABB, 0xCCDD], bits![u8, Msb0;], &[], vec![0xAA, 0xBB, 0xCC, 0xDD]),
        case::predicate_le([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(16), (|v: &u16| *v == 0xBBAA).into(), vec![0xBBAA], bits![u8, Msb0;], &[0xcc, 0xdd], vec![0xAA, 0xBB]),
        case::predicate_be([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Big, Some(16), (|v: &u16| *v == 0xAABB).into(), vec![0xAABB], bits![u8, Msb0;], &[0xcc, 0xdd], vec![0xAA, 0xBB]),
        case::bytes_le([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(16), BitSize(16).into(), vec![0xBBAA], bits![u8, Msb0;], &[0xcc, 0xdd], vec![0xAA, 0xBB]),
        case::bytes_be([0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Big, Some(16), BitSize(16).into(), vec![0xAABB], bits![u8, Msb0;], &[0xcc, 0xdd], vec![0xAA, 0xBB]),
    )]
    fn test_vec_reader_write<Predicate: FnMut(&u16) -> bool>(
        input: &[u8],
        endian: Endian,
        bit_size: Option<usize>,
        limit: Limit<u16, Predicate>,
        expected: Vec<u16>,
        expected_rest_bits: &BitSlice<u8, Msb0>,
        expected_rest_bytes: &[u8],
        expected_write: Vec<u8>,
    ) {
        let input_clone = input;
        // Unwrap here because all test cases are `Some`.
        let bit_size = bit_size.unwrap();

        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let res_read =
            Vec::<u16>::from_reader_with_ctx(&mut reader, (limit, (endian, BitSize(bit_size))))
                .unwrap();
        assert_eq!(expected, res_read);
        assert_eq!(
            reader.rest(),
            expected_rest_bits.iter().by_vals().collect::<Vec<bool>>()
        );
        let mut buf = vec![];
        cursor.read_to_end(&mut buf).unwrap();
        assert_eq!(expected_rest_bytes, buf);

        let mut writer = Writer::new(Cursor::new(vec![]));
        res_read
            .to_writer(&mut writer, (endian, BitSize(bit_size)))
            .unwrap();
        assert_eq!(expected_write, writer.inner.into_inner());

        assert_eq!(input_clone[..expected_write.len()].to_vec(), expected_write);
    }

    mod read_exact_tests {
        use super::*;
        use crate::DekuError;
        use crate::ctx::ReadExact;
        use crate::error::NeedSize;
        use crate::reader::Reader;
        use std::io::Cursor;

        #[test]
        fn read_exact_success() {
            let data = vec![0xAA, 0xBB, 0xCC, 0xDD];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(4)).unwrap();
            assert_eq!(result, vec![0xAA, 0xBB, 0xCC, 0xDD]);
        }

        #[test]
        fn read_exact_partial() {
            let data = vec![0xAA, 0xBB, 0xCC, 0xDD];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(2)).unwrap();
            assert_eq!(result, vec![0xAA, 0xBB]);
            // remaining bytes still available
            let mut rest = vec![];
            cursor.read_to_end(&mut rest).unwrap();
            assert_eq!(rest, vec![0xCC, 0xDD]);
        }

        #[test]
        fn read_exact_not_enough_data() {
            let data = vec![0xAA, 0xBB];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(10));
            assert_eq!(
                result.unwrap_err(),
                DekuError::Incomplete(NeedSize::new(10 * 8))
            );
        }

        #[test]
        fn read_exact_empty_input() {
            let data: Vec<u8> = vec![];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(1));
            assert_eq!(result.unwrap_err(), DekuError::Incomplete(NeedSize::new(8)));
        }

        #[test]
        fn read_exact_zero_bytes() {
            let data = vec![0xAA];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(0)).unwrap();
            assert!(result.is_empty());
        }

        /// This test verifies the seek-based bounds check prevents
        /// a huge allocation when the requested count far exceeds
        /// available data. Without the fix, this would attempt to
        /// allocate ~1GB and zero-fill it before failing.
        #[test]
        fn read_exact_large_count_small_buffer_no_alloc() {
            let data = vec![0x01, 0x02, 0x03];
            let mut cursor = Cursor::new(data);
            let mut reader = Reader::new(&mut cursor);
            let result = Vec::<u8>::from_reader_with_ctx(&mut reader, ReadExact(1_073_741_824));
            assert_eq!(
                result.unwrap_err(),
                DekuError::Incomplete(NeedSize::new(1_073_741_824 * 8))
            );
        }
    }
}
