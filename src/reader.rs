//! Reader for reader functions

use no_std_io::io::{ErrorKind, Read, Seek, SeekFrom};

use crate::{DekuError, ctx::Order, prelude::NeedSize};

#[cfg(all(feature = "bits", feature = "alloc"))]
use crate::bitvec::BitVec;
#[cfg(feature = "bits")]
use crate::bitvec::{BitSlice, BitSliceMut, Msb0};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
#[cfg(feature = "bits")]
use core::cmp::Ordering;

#[cfg(feature = "logging")]
use log;

/// Return from `read_bytes`
pub enum ReaderRet {
    /// Successfully read bytes
    Bytes,
    /// Successfully read bits
    #[cfg(all(feature = "bits", feature = "alloc"))]
    Bits(Option<BitVec<u8, Msb0>>),
}

/// Bits or Byte stored from previous read, such as the case of id_pat
#[derive(Debug, Clone)]
pub enum Leftover {
    /// byte value
    Byte(u8),
    /// bit values
    #[cfg(feature = "bits")]
    Bits(crate::BoundedBitVec<[u8; 1], Msb0>),
}

/// Reader to use with `from_reader_with_ctx`
pub struct Reader<R: Read + Seek> {
    inner: R,
    /// bits stored from previous reads that didn't read to the end of a byte size
    pub leftover: Option<Leftover>,
    /// Amount of bits read during the use of [read_bits](Reader::read_bits) and [read_bytes](Reader::read_bytes)
    pub bits_read: usize,
}

impl<R: Read + Seek> Seek for Reader<R> {
    #[inline]
    fn seek(&mut self, pos: SeekFrom) -> no_std_io::io::Result<u64> {
        #[cfg(feature = "logging")]
        log::trace!("seek: {pos:?}");

        // In general, we want the following behavior for seek:
        // - FromStart and FromEnd should discard any leftover
        // - FromCurrent should seek to a byte boundary and then update the leftover to be bits from before the new position (if applicable)
        // - They all should keep bits_read up to date correctly

        if pos == SeekFrom::Current(0) {
            self.inner.seek(pos)
        } else {
            let read_ahead = match self.leftover {
                #[cfg(feature = "bits")]
                Some(Leftover::Bits(ref b)) if !b.is_empty() => 1,
                Some(Leftover::Byte(_)) => 1,
                _ => 0,
            };
            let pos = match pos {
                SeekFrom::Current(x) => SeekFrom::Current(x - read_ahead),
                absolute => {
                    self.leftover = None;
                    absolute
                }
            };
            let new_pos = self.inner.seek(pos)?;
            // This will update to be on the current byte boundary. Note that this may need to be adjusted in case of leftover bits.
            self.bits_read = usize::try_from(new_pos)
                .unwrap_or(usize::MAX)
                .saturating_mul(8);

            // We implicitly consumed that byte already by using the read_ahead during seek.
            if let Some(Leftover::Byte(_)) = &mut self.leftover {
                self.leftover = None;
            }
            #[cfg(feature = "bits")]
            if let Some(Leftover::Bits(bits)) = &mut self.leftover {
                let len_leftover = bits.len();
                let mut read_byte = [0u8; 1];
                // This will implicitly move the Cursor forward one byte again. So, same as before.
                self.inner.read_exact(&mut read_byte)?;

                *bits = (&read_byte.view_bits()[8 - len_leftover..]).into();
                self.bits_read += 8 - len_leftover;
            };

            Ok(new_pos)
        }
    }
}

impl<R: Read + Seek> AsMut<R> for Reader<R> {
    #[inline]
    fn as_mut(&mut self) -> &mut R {
        &mut self.inner
    }
}

/// The body of [`Reader::read_bits_uint_msb0`] for at most [`NARROW_BITS`],
/// for its two entries to share.
#[cfg(feature = "bits")]
macro_rules! narrow_read {
    ($self:ident, $amt:ident) => {{
        let (reader, amt) = (&mut *$self, $amt);
        let mut acc: u64 = 0;
        let mut have: usize = 0;
        match reader.leftover.take() {
            Some(Leftover::Byte(byte)) => {
                acc = u64::from(byte);
                have = 8;
            }
            Some(Leftover::Bits(bits)) => {
                let (byte, size) = bits.as_msb0_byte();
                if size != 0 {
                    acc = u64::from(byte >> (8 - size));
                    have = size;
                }
            }
            None => {}
        }

        // One byte at a time, for the reasons `read_bits_uint_msb0_wide` gives.
        while have < amt {
            let mut buf = [0u8; 1];
            if let Err(e) = reader.inner.read_exact(&mut buf) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(DekuError::Incomplete(NeedSize::new(amt)));
                }
                return Err(DekuError::Io(e.kind()));
            }
            acc = (acc << 8) | u64::from(buf[0]);
            have += 8;
        }

        let rest = have - amt;
        let value = (acc >> rest) & ((1u64 << amt) - 1);
        if rest != 0 {
            let tail = (acc & ((1u64 << rest) - 1)) as u8;
            reader.leftover = Some(Leftover::Bits(crate::BoundedBitVec::from_msb0_byte(
                tail << (8 - rest),
                rest,
            )));
        }

        reader.bits_read += amt;
        Ok(value)
    }};
}

/// A 56-bit read leaves room in a `u64` for up to one byte of buffered input.
#[cfg(feature = "bits")]
const NARROW_BITS: usize = 56;

impl<R: Read + Seek> Reader<R> {
    /// Create a new `Reader`
    #[inline]
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            leftover: None,
            bits_read: 0,
        }
    }

    /// Consume self, returning inner Reader
    #[inline]
    pub fn into_inner(self) -> R {
        self.inner
    }

    /// Return the unused bits
    ///
    /// Once the parsing is complete for a struct, if the total size of the field using the `bits` attribute
    /// isn't byte aligned the returned values could be unexpected as the "Read" will always read
    /// to a full byte.
    ///
    /// ```rust
    /// use deku::prelude::*;
    ///
    /// # #[cfg(feature = "std")]
    /// use std::io::Cursor;
    ///
    /// # #[cfg(feature = "bits")]
    /// #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
    /// #[deku(endian = "big")]
    /// struct DekuTest {
    ///     #[deku(bits = 4)]
    ///     field_a: u8,
    ///     #[deku(bits = 2)]
    ///     field_b: u8,
    /// }
    ///
    /// # #[cfg(feature = "bits")]
    /// # fn main() {
    /// //                       |         | <= this entire byte is Read
    /// let data: Vec<u8> = vec![0b0110_1101, 0xbe, 0xef];
    /// let mut cursor = no_std_io::io::Cursor::new(data);
    /// let mut reader = Reader::new(&mut cursor);
    /// let val = DekuTest::from_reader_with_ctx(&mut reader, ()).unwrap();
    /// assert_eq!(DekuTest {
    ///     field_a: 0b0110,
    ///     field_b: 0b11,
    /// }, val);
    ///
    /// // last 2 bits in that byte
    /// assert_eq!(reader.rest(), vec![false, true]);
    /// # }
    ///
    /// # #[cfg(not(feature = "bits"))]
    /// # fn main() {}
    /// ```
    #[inline]
    #[cfg(feature = "alloc")]
    pub fn rest(&mut self) -> Vec<bool> {
        #[cfg(feature = "bits")]
        match &self.leftover {
            Some(Leftover::Bits(bits)) => {
                debug_assert!(bits.len() <= 8);
                bits.as_bitslice().iter().collect()
            }
            Some(Leftover::Byte(byte)) => {
                let bytes: &[u8] = &[*byte];
                BitVec::<u8, Msb0>::from_slice(bytes)
                    .as_bitslice()
                    .iter()
                    .collect()
            }
            None => alloc::vec![],
        }
        #[cfg(not(feature = "bits"))]
        alloc::vec![]
    }

    /// Probe for the end of the reader while preserving any available byte for later reads through
    /// this `Reader`.
    ///
    /// Returns `Ok(true)` when the probe reaches [`ErrorKind::UnexpectedEof`]. Returns `Ok(false)`
    /// if a byte or bits are already buffered, or if a byte is available from the underlying
    /// reader. When the probe reads a byte, it buffers it for later reads through this `Reader`;
    /// the underlying reader advances, but `bits_read` does not. Reading from the underlying
    /// reader directly or calling [`into_inner`](Self::into_inner) bypasses that buffered byte.
    /// Other I/O errors are returned as `Err(DekuError::Io(error.kind()))`.
    #[inline]
    pub fn try_end(&mut self) -> Result<bool, DekuError> {
        if self.leftover.is_some() {
            #[cfg(feature = "logging")]
            log::trace!("not end");
            Ok(false)
        } else {
            let mut buf = [0; 1];
            match self.inner.read_exact(&mut buf) {
                Ok(()) => {
                    #[cfg(feature = "logging")]
                    log::trace!("not end: read {buf:02x?}");

                    self.leftover = Some(Leftover::Byte(buf[0]));
                    Ok(false)
                }
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                    #[cfg(feature = "logging")]
                    log::trace!("end");
                    Ok(true)
                }
                Err(e) => Err(DekuError::Io(e.kind())),
            }
        }
    }

    /// Used at the beginning of `from_reader`.
    ///
    /// This will increment `bits_read`.
    // TODO: maybe send into read_bytes() if amt >= 8
    #[inline]
    #[allow(unused_mut)]
    pub fn skip_bits(&mut self, mut amt: usize, _order: Order) -> Result<(), DekuError> {
        #[cfg(feature = "bits")]
        {
            #[cfg(feature = "logging")]
            log::trace!("skip_bits: {amt}");

            if let Some(Leftover::Byte(byte)) = self.leftover {
                self.leftover = Some(Leftover::Bits(BitArray::from([byte]).into()));
            }

            if let Some(Leftover::Bits(bits)) = &self.leftover {
                let needed = core::cmp::min(amt, bits.len());
                amt -= needed;
                // A leftover byte gives 8 bits, which `skip_few_bits` does not take.
                if needed < 8 {
                    self.skip_few_bits(needed, _order)?;
                } else {
                    let mut buf = bitarr!(u8, Msb0; 0; 8);
                    self.read_bits_into(&mut buf[..needed], _order)?;
                }
            }

            let bytes_amt = amt / 8;
            let bits_amt = amt % 8;

            // first, seek with bytes
            if bytes_amt != 0 {
                debug_assert_eq!(self.bits_read % 8, 0);
                self.seek(SeekFrom::Current(
                    i64::try_from(bytes_amt).expect("could not convert seek usize into i64"),
                ))
                .map_err(|e| DekuError::Io(e.kind()))?;
            }

            // Save, and keep the leftover bits since the read will most likely be less than a byte
            // Note that the leftover bits are kept in self.leftover
            self.skip_few_bits(bits_amt, _order)?;
        }

        #[cfg(not(feature = "bits"))]
        {
            if amt > 0 {
                return Err(crate::deku_error!(
                    DekuError::InvalidParam,
                    "requires deku feature: bits"
                ));
            }
        }
        Ok(())
    }

    /// Skip fewer than eight bits. For `Msb0`, discard the integer result
    /// to avoid copying the skipped bits into a temporary bit slice.
    #[inline]
    #[cfg(feature = "bits")]
    fn skip_few_bits(&mut self, amt: usize, order: Order) -> Result<(), DekuError> {
        debug_assert!(amt < 8);
        if amt == 0 {
            return Ok(());
        }
        if order == Order::Msb0 {
            self.read_bits_uint_msb0(amt)?;
            return Ok(());
        }
        let mut buf = bitarr!(u8, Msb0; 0; 8);
        self.read_bits_into(&mut buf[..amt], order)
    }

    /// Attempt to read bits from `Reader`. If enough bits are already "Read",
    /// we just grab enough bits to satisfy `dst.len()`, but will also "Read"
    /// more from the stream and store the leftovers if enough are not already
    /// "Read".
    ///
    /// # Guarantees
    /// - if Some(bits), `dst` will be filled and `self.bits_read` will increase
    ///   by `dst.len()`.
    /// - Implementation will not allocate on the heap
    ///
    /// # Params
    /// `order` - The order by which to interpret the read bits
    /// `dst` - The slice used as the destination for the read bits
    #[inline(never)]
    #[cfg(feature = "bits")]
    pub fn read_bits_into(
        &mut self,
        dst: &mut BitSliceMut<'_, u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        #[cfg(feature = "logging")]
        log::trace!("read_bits_into: {order:?}, {:?}", dst.len());

        if dst.is_empty() {
            return Ok(());
        }

        let mut leftover = None;
        core::mem::swap(&mut leftover, &mut self.leftover);

        if let Some(Leftover::Byte(byte)) = leftover {
            leftover = Some(Leftover::Bits(crate::BoundedBitVec::from_msb0_byte(
                byte, 8,
            )));
        }

        let previous_len = if let Some(Leftover::Bits(bits)) = &leftover {
            bits.len()
        } else {
            0
        };

        match dst.len().cmp(&previous_len) {
            Ordering::Less => {
                let Some(Leftover::Bits(mut bits)) = leftover else {
                    unreachable!();
                };
                debug_assert!(bits.len() <= 8);
                match order {
                    Order::Lsb0 => {
                        let used = bits.split_off(bits.len() - dst.len());
                        dst.copy_from_bitslice(&used.as_bitslice());
                        self.leftover = Some(Leftover::Bits(bits));
                    }
                    Order::Msb0 => {
                        let used = bits.split_off(dst.len());
                        dst.copy_from_bitslice(&bits.as_bitslice());
                        self.leftover = Some(Leftover::Bits(used));
                    }
                }
            }
            Ordering::Equal => {
                let Some(Leftover::Bits(bits)) = leftover else {
                    unreachable!();
                };
                debug_assert!(bits.len() <= 8);
                dst.copy_from_bitslice(&bits.as_bitslice());
            }
            Ordering::Greater => {
                let (start, end) = if order == Order::Lsb0 {
                    let need = dst.len() - previous_len;
                    let start = need % 8;
                    (start, need)
                } else if let Some(Leftover::Bits(bits)) = &leftover {
                    debug_assert_eq!(order, Order::Msb0);
                    let end = bits.len();
                    dst.copy_from_bitslice_at(0, &bits.as_bitslice());
                    (end, dst.len())
                } else {
                    (0, dst.len())
                };

                // Read full bytes into the destination. Lsb0 fills complete
                // chunks from the right so the byte stream is interpreted
                // least-significant chunk first.
                if order == Order::Lsb0 {
                    let remainder_len = end % 8;
                    let full_chunks = end / 8;
                    for chunk in (0..full_chunks).rev() {
                        let mut buf = [0u8; 1];
                        if let Err(e) = self.inner.read_exact(&mut buf) {
                            if e.kind() == ErrorKind::UnexpectedEof {
                                return Err(DekuError::Incomplete(NeedSize::new(dst.len())));
                            }
                            return Err(DekuError::Io(e.kind()));
                        }
                        let target = remainder_len + chunk * 8;
                        let source = BitSlice::<u8, Msb0>::from_slice(&buf);
                        dst.copy_from_bitslice_at(target, &source);
                    }

                    if remainder_len != 0 {
                        let mut buf = [0u8; 1];
                        if let Err(e) = self.inner.read_exact(&mut buf) {
                            if e.kind() == ErrorKind::UnexpectedEof {
                                return Err(DekuError::Incomplete(NeedSize::new(dst.len())));
                            }
                            return Err(DekuError::Io(e.kind()));
                        }
                        let source = BitSlice::<u8, Msb0>::from_slice(&buf);
                        let used = source.subslice(8 - remainder_len, 8);
                        dst.copy_from_bitslice_at(0, &used);
                        let rest = source.subslice(0, 8 - remainder_len);
                        self.leftover = Some(Leftover::Bits((&rest).into()));
                    }
                    if let Some(Leftover::Bits(bits)) = leftover {
                        dst.copy_from_bitslice_at(end, &bits.as_bitslice());
                    }
                } else {
                    debug_assert_eq!(order, Order::Msb0);
                    let available = end - start;
                    let full_chunks = available / 8;
                    for chunk in 0..full_chunks {
                        let mut buf = [0u8; 1];
                        if let Err(e) = self.inner.read_exact(&mut buf) {
                            if e.kind() == ErrorKind::UnexpectedEof {
                                return Err(DekuError::Incomplete(NeedSize::new(dst.len())));
                            }
                            return Err(DekuError::Io(e.kind()));
                        }
                        let target = start + chunk * 8;
                        let source = BitSlice::<u8, Msb0>::from_slice(&buf);
                        dst.copy_from_bitslice_at(target, &source);
                    }

                    let remainder_len = available % 8;
                    if remainder_len != 0 {
                        let mut buf = [0u8; 1];
                        if let Err(e) = self.inner.read_exact(&mut buf) {
                            if e.kind() == ErrorKind::UnexpectedEof {
                                return Err(DekuError::Incomplete(NeedSize::new(dst.len())));
                            }
                            return Err(DekuError::Io(e.kind()));
                        }
                        let source = BitSlice::<u8, Msb0>::from_slice(&buf);
                        let used = source.subslice(0, remainder_len);
                        dst.copy_from_bitslice_at(start + full_chunks * 8, &used);
                        let rest = source.subslice(remainder_len, 8);
                        self.leftover = Some(Leftover::Bits((&rest).into()));
                    }
                }
            }
        }

        self.bits_read += dst.len();
        Ok(())
    }

    /// Reads `amt` bits (`1..=64`) most-significant-bit first, returning them
    /// right-aligned in a `u64`.
    ///
    /// Public because the derive calls it to read a run of contiguous
    /// big-endian `Msb0` bit-fields in one go.
    ///
    /// This is the integer fast path for the common big-endian / `Msb0` case. It
    /// is equivalent to `read_bits_into` followed by `load_be`, but the value
    /// never touches a `BitSlice`: the leftover is a byte and a length, so
    /// serving a field is a shift and a mask. `read_bits_into` instead rebuilds a
    /// `BoundedBitVec` per call, whose bit-unaligned `copy_from_bitslice` falls
    /// back to copying one bit at a time.
    ///
    /// Reads whole bytes from the stream only when the leftover cannot satisfy
    /// `amt`, exactly as `read_bits_into` does, so it consumes no more input.
    #[inline]
    #[cfg(feature = "bits")]
    pub fn read_bits_uint_msb0(&mut self, amt: usize) -> Result<u64, DekuError> {
        debug_assert!((1..=64).contains(&amt));
        if amt <= NARROW_BITS {
            self.read_bits_uint_msb0_narrow(amt)
        } else {
            self.read_bits_uint_msb0_wide(amt)
        }
    }

    /// Read `N` bits in `Msb0` order, where `N` is in `1..=64`.
    /// The derive uses this for eligible enum IDs so the compiler can fold
    /// width-dependent masks and shifts. Inlining the same code into bit
    /// runs increased instruction counts in the original `bebits` benchmarks.
    #[inline(always)]
    #[cfg(feature = "bits")]
    pub fn read_bits_uint_msb0_const<const N: usize>(&mut self) -> Result<u64, DekuError> {
        const { assert!(N >= 1 && N <= 64) };
        if N <= NARROW_BITS {
            self.read_bits_uint_msb0_narrow_inlined(N)
        } else {
            self.read_bits_uint_msb0_wide(N)
        }
    }

    /// Use a `u64` accumulator for reads of up to [`NARROW_BITS`] bits.
    #[inline]
    #[cfg(feature = "bits")]
    fn read_bits_uint_msb0_narrow(&mut self, amt: usize) -> Result<u64, DekuError> {
        narrow_read!(self, amt)
    }

    /// Keep the constant-width and runtime-width entry points separate
    /// so only the constant-width path requests `inline(always)`.
    #[inline(always)]
    #[cfg(feature = "bits")]
    fn read_bits_uint_msb0_narrow_inlined(&mut self, amt: usize) -> Result<u64, DekuError> {
        narrow_read!(self, amt)
    }

    /// Use a `u128` accumulator for reads of 57 to 64 bits plus buffered input.
    #[inline]
    #[cfg(feature = "bits")]
    fn read_bits_uint_msb0_wide(&mut self, amt: usize) -> Result<u64, DekuError> {
        // Up to 7 leftover bits plus 64 requested does not fit a u64.
        let mut acc: u128 = 0;
        let mut have: usize = 0;
        match self.leftover.take() {
            Some(Leftover::Byte(byte)) => {
                acc = u128::from(byte);
                have = 8;
            }
            Some(Leftover::Bits(bits)) => {
                let (byte, size) = bits.as_msb0_byte();
                if size != 0 {
                    acc = u128::from(byte >> (8 - size));
                    have = size;
                }
            }
            None => {}
        }

        // One byte at a time, which reads exactly as much as the field needs and
        // no more. Batching the whole field into one variable-length `read_exact`
        // wins on a microbenchmark but loses on a realistic multi-protocol
        // pipeline. Tried three times: with narrow fields, with a `need == 1`
        // fast path, and again after the derive started batching runs so the
        // reads are wide. Slower every time.
        //
        // See benches/protocol_pipeline{,_callgrind}.rs for more testing to "prove"
        // the above statement.
        while have < amt {
            let mut buf = [0u8; 1];
            if let Err(e) = self.inner.read_exact(&mut buf) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(DekuError::Incomplete(NeedSize::new(amt)));
                }
                return Err(DekuError::Io(e.kind()));
            }
            acc = (acc << 8) | u128::from(buf[0]);
            have += 8;
        }

        let rest = have - amt;
        let value = ((acc >> rest) as u64) & (u64::MAX >> (64 - amt));
        if rest != 0 {
            let tail = (acc & ((1u128 << rest) - 1)) as u8;
            self.leftover = Some(Leftover::Bits(crate::BoundedBitVec::from_msb0_byte(
                tail << (8 - rest),
                rest,
            )));
        }

        self.bits_read += amt;
        Ok(value)
    }

    /// Attempt to read bits from `Reader`. If enough bits are already "Read", we just grab
    /// enough bits to satisfy `amt`, but will also "Read" more from the stream and store the
    /// leftovers if enough are not already "Read".
    ///
    /// # Guarantees
    /// - if Some(bits), the returned `BitVec` will have the size of `amt` and
    ///   `self.bits_read` will increase by `amt`
    ///
    /// # Params
    /// `amt`    - Amount of bits that will be read
    #[inline(never)]
    #[cfg(all(feature = "bits", feature = "alloc"))]
    pub fn read_bits(
        &mut self,
        amt: usize,
        order: Order,
    ) -> Result<Option<BitVec<u8, Msb0>>, DekuError> {
        let mut vec = BitVec::repeat(false, amt);

        if order == Order::Msb0 && self.leftover.is_none() {
            let full_bytes = amt / 8;
            let remainder = amt % 8;

            if full_bytes != 0 {
                if let Err(e) = self
                    .inner
                    .read_exact(&mut vec.as_raw_slice_mut()[..full_bytes])
                {
                    if e.kind() == ErrorKind::UnexpectedEof {
                        return Err(DekuError::Incomplete(NeedSize::new(amt)));
                    }
                    return Err(DekuError::Io(e.kind()));
                }
            }

            if remainder != 0 {
                let mut tail = [0u8; 1];
                if let Err(e) = self.inner.read_exact(&mut tail) {
                    if e.kind() == ErrorKind::UnexpectedEof {
                        return Err(DekuError::Incomplete(NeedSize::new(amt)));
                    }
                    return Err(DekuError::Io(e.kind()));
                }
                vec.as_raw_slice_mut()[full_bytes] = tail[0] & (u8::MAX << (8 - remainder));
                self.leftover = Some(Leftover::Bits(crate::BoundedBitVec::from_msb0_byte(
                    tail[0] << remainder,
                    8 - remainder,
                )));
            }

            self.bits_read += amt;
            return Ok(Some(vec));
        }

        if order == Order::Lsb0 && self.leftover.is_none() {
            return self.read_bits_lsb0_direct(vec, amt);
        }

        let mut bits = vec.as_mut_bitslice();
        self.read_bits_into(&mut bits, order)?;
        Ok(Some(vec))
    }

    #[inline(never)]
    #[cfg(all(feature = "bits", feature = "alloc"))]
    fn read_bits_lsb0_direct(
        &mut self,
        mut vec: BitVec<u8, Msb0>,
        amt: usize,
    ) -> Result<Option<BitVec<u8, Msb0>>, DekuError> {
        if let Err(e) = self.inner.read_exact(vec.as_raw_slice_mut()) {
            if e.kind() == ErrorKind::UnexpectedEof {
                return Err(DekuError::Incomplete(NeedSize::new(amt)));
            }
            return Err(DekuError::Io(e.kind()));
        }

        let remainder = amt % 8;
        let raw = vec.as_raw_slice_mut();
        if remainder == 0 {
            raw.reverse();
        } else {
            let tail = raw[raw.len() - 1];
            raw.reverse();

            let shift = 8 - remainder;
            let mask = (1u8 << remainder) - 1;
            if raw.len() == 1 {
                raw[0] = (tail & mask) << shift;
            } else {
                let last = raw.len() - 1;
                let mut right = raw[last];
                raw[last] = right << shift;
                for index in (1..last).rev() {
                    let current = raw[index];
                    raw[index] = (current << shift) | (right >> remainder);
                    right = current;
                }
                raw[0] = ((tail & mask) << shift) | (right >> remainder);
            }

            self.leftover = Some(Leftover::Bits(crate::BoundedBitVec::from_msb0_byte(
                tail & (u8::MAX << remainder),
                8 - remainder,
            )));
        }

        self.bits_read += amt;
        Ok(Some(vec))
    }

    /// Attempt to read bytes from `Reader`. This will return `ReaderRet::Bytes` with a valid
    /// `buf` of bytes if we have no "leftover" bytes and thus are byte aligned. If we are not byte
    /// aligned, this will call `read_bits` and return `ReaderRet::Bits(_)` of size `amt` * 8.
    ///
    /// # Params
    /// `amt`    - Amount of bytes that will be read
    /// `buf`    - result bytes
    #[inline(always)]
    pub fn read_bytes(
        &mut self,
        amt: usize,
        buf: &mut [u8],
        order: Order,
    ) -> Result<ReaderRet, DekuError> {
        #[cfg(feature = "logging")]
        log::trace!("read_bytes: requesting {amt} bytes");

        if buf.len() < amt {
            return Err(crate::deku_error!(
                DekuError::InvalidParam,
                "buffer is too small"
            ));
        }
        if amt == 0 {
            return Ok(ReaderRet::Bytes);
        }

        if self.leftover.is_none() {
            if let Err(e) = self.inner.read_exact(&mut buf[..amt]) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(DekuError::Incomplete(NeedSize::new(amt * 8)));
                }
                return Err(DekuError::Io(e.kind()));
            }

            let bits_read = amt * 8;
            self.bits_read += bits_read;

            #[cfg(feature = "logging")]
            log::trace!("read_bytes: returning {:02x?}", &buf[..amt]);

            return Ok(ReaderRet::Bytes);
        }

        // Trying to keep this not in the hot path
        self.read_bytes_other(amt, buf, order)
    }

    fn read_bytes_other(
        &mut self,
        amt: usize,
        buf: &mut [u8],
        _order: Order,
    ) -> Result<ReaderRet, DekuError> {
        #[cfg(not(feature = "bits"))]
        let _ = _order;

        match self.leftover {
            Some(Leftover::Byte(byte)) => self.read_bytes_leftover(buf, byte, amt),
            #[cfg(feature = "bits")]
            Some(Leftover::Bits(_)) => {
                let mut slice = BitSliceMut::from_slice(&mut buf[..amt]);
                self.read_bits_into(&mut slice, _order)?;
                if _order == Order::Lsb0 {
                    buf[..amt].reverse();
                }
                Ok(ReaderRet::Bytes)
            }
            _ => unreachable!(),
        }
    }

    fn read_bytes_leftover(
        &mut self,
        buf: &mut [u8],
        byte: u8,
        amt: usize,
    ) -> Result<ReaderRet, DekuError> {
        buf[0] = byte;

        #[cfg(feature = "logging")]
        log::trace!("read_bytes_leftover: using previous read {:02x?}", buf[0]);

        self.leftover = None;
        let remaining = amt - 1;
        if remaining == 0 {
            #[cfg(feature = "logging")]
            log::trace!("read_bytes_const_leftover: returning {buf:02x?}");

            self.bits_read += amt * 8;
            return Ok(ReaderRet::Bytes);
        }
        let buf_len = buf.len();
        if buf_len < remaining {
            return Err(DekuError::Incomplete(NeedSize::new(remaining * 8)));
        }
        if let Err(e) = self
            .inner
            .read_exact(&mut buf[amt - remaining..][..remaining])
        {
            if e.kind() == ErrorKind::UnexpectedEof {
                return Err(DekuError::Incomplete(NeedSize::new(remaining * 8)));
            }
            return Err(DekuError::Io(e.kind()));
        }
        self.bits_read += amt * 8;

        #[cfg(feature = "logging")]
        log::trace!("read_bytes_leftover: returning {buf:02x?}");

        Ok(ReaderRet::Bytes)
    }

    /// Attempt to read bytes from `Reader`. This will return `ReaderRet::Bytes` with a valid
    /// `buf` of bytes if we have no "leftover" bytes and thus are byte aligned. If we are not byte
    /// aligned, this will call `read_bits` and return `ReaderRet::Bits(_)` of size `N` * 8.
    ///
    /// # Params
    /// `buf`    - result bytes
    #[inline(always)]
    pub fn read_bytes_const<const N: usize>(
        &mut self,
        buf: &mut [u8; N],
        order: Order,
    ) -> Result<ReaderRet, DekuError> {
        #[cfg(feature = "logging")]
        log::trace!("read_bytes_const: requesting {N} bytes");

        if N == 0 {
            return Ok(ReaderRet::Bytes);
        }

        if self.leftover.is_none() {
            if let Err(e) = self.inner.read_exact(buf) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(DekuError::Incomplete(NeedSize::new(N * 8)));
                }
                return Err(DekuError::Io(e.kind()));
            }

            self.bits_read += N * 8;

            #[cfg(feature = "logging")]
            log::trace!("read_bytes_const: returning {buf:02x?}");

            return Ok(ReaderRet::Bytes);
        }

        // Trying to keep this not in the hot path
        self.read_bytes_const_other::<N>(buf, order)
    }

    fn read_bytes_const_other<const N: usize>(
        &mut self,
        buf: &mut [u8; N],
        _order: Order,
    ) -> Result<ReaderRet, DekuError> {
        #[cfg(not(feature = "bits"))]
        let _ = _order;

        match self.leftover {
            Some(Leftover::Byte(byte)) => {
                self.read_bytes_const_leftover(buf, byte)?;
                Ok(ReaderRet::Bytes)
            }
            #[cfg(feature = "bits")]
            Some(Leftover::Bits(_)) => {
                let mut slice = BitSliceMut::from_slice(buf);
                self.read_bits_into(&mut slice, _order)?;
                if _order == Order::Lsb0 {
                    buf.reverse();
                }
                Ok(ReaderRet::Bytes)
            }
            _ => unreachable!(),
        }
    }

    /// Attempt to read bytes from `Reader` into `buf`, taking care of the case
    /// where we're not byte-aligned with respect to the data source.
    ///
    /// # Guarantees
    /// - Implementation will not allocate on the heap
    ///
    /// # Params
    /// `buf` - result bytes
    #[inline]
    pub fn read_bytes_const_into<const N: usize>(
        &mut self,
        buf: &mut [u8; N],
        order: Order,
    ) -> Result<(), DekuError> {
        #[cfg(not(feature = "bits"))]
        let _ = order;

        if N == 0 {
            return Ok(());
        }

        if self.leftover.is_none() {
            if let Err(e) = self.inner.read_exact(buf) {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Err(DekuError::Incomplete(NeedSize::new(N * 8)));
                }
                return Err(DekuError::Io(e.kind()));
            }
            self.bits_read += N * 8;

            return Ok(());
        }

        // Trying to keep this not in the hot path
        self.read_bytes_const_into_other::<N>(buf, order)
    }

    fn read_bytes_const_into_other<const N: usize>(
        &mut self,
        buf: &mut [u8; N],
        _order: Order,
    ) -> Result<(), DekuError> {
        #[cfg(not(feature = "bits"))]
        let _ = _order;

        match self.leftover {
            Some(Leftover::Byte(byte)) => self.read_bytes_const_leftover(buf, byte),
            #[cfg(feature = "bits")]
            Some(Leftover::Bits(_)) => {
                let mut slice = BitSliceMut::from_slice(buf);
                self.read_bits_into(&mut slice, _order)?;
                if _order == Order::Lsb0 {
                    buf.reverse();
                }
                Ok(())
            }
            None => unreachable!(),
        }
    }

    fn read_bytes_const_leftover<const N: usize>(
        &mut self,
        buf: &mut [u8; N],
        byte: u8,
    ) -> Result<(), DekuError> {
        buf[0] = byte;

        #[cfg(feature = "logging")]
        log::trace!(
            "read_bytes_const_leftover: using previous read {:02x?}",
            buf[0]
        );

        self.leftover = None;
        let remaining = N - 1;
        if remaining == 0 {
            #[cfg(feature = "logging")]
            log::trace!("read_bytes_const_leftover: returning {buf:02x?}");
            self.bits_read += N * 8;

            return Ok(());
        }
        let buf_len = buf.len();
        if buf_len < remaining {
            return Err(DekuError::Incomplete(NeedSize::new(remaining * 8)));
        }
        if let Err(e) = self
            .inner
            .read_exact(&mut buf[N - remaining..][..remaining])
        {
            if e.kind() == ErrorKind::UnexpectedEof {
                return Err(DekuError::Incomplete(NeedSize::new(remaining * 8)));
            }
            return Err(DekuError::Io(e.kind()));
        }
        self.bits_read += N * 8;

        #[cfg(feature = "logging")]
        log::trace!("read_bytes_const_leftover: returning {buf:02x?}");

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(feature = "alloc", feature = "bits"))]
    use crate::bitvec;
    #[cfg(all(feature = "alloc", feature = "bits"))]
    use alloc::vec;
    use hexlit::hex;
    use no_std_io::io::{Cursor, Error, ErrorKind, Read, Seek, SeekFrom};
    #[cfg(feature = "bits")]
    use rstest::rstest;

    struct ErrorReader {
        kind: ErrorKind,
    }

    fn assert_need_eight<T>(result: Result<T, DekuError>) {
        assert!(matches!(
            result,
            Err(DekuError::Incomplete(size)) if size == NeedSize::new(8)
        ));
    }

    #[cfg(feature = "bits")]
    fn assert_bit_values<O>(actual: BitSlice<'_, u8, O>, expected: &[bool]) {
        assert_eq!(actual.len(), expected.len());
        for (index, expected_bit) in expected.iter().enumerate() {
            assert_eq!(actual.get(index), *expected_bit, "bit {index}");
        }
    }

    impl Read for ErrorReader {
        fn read(&mut self, _buf: &mut [u8]) -> no_std_io::io::Result<usize> {
            Err(Error::new(self.kind, "test read error"))
        }
    }

    impl Seek for ErrorReader {
        fn seek(&mut self, _pos: SeekFrom) -> no_std_io::io::Result<u64> {
            Ok(0)
        }
    }

    #[test]
    fn try_end_propagates_arbitrary_io_errors() {
        let mut reader = Reader::new(ErrorReader {
            kind: ErrorKind::Other,
        });

        assert_eq!(reader.try_end(), Err(DekuError::Io(ErrorKind::Other)));
        assert!(reader.leftover.is_none());
    }

    #[test]
    fn zero_length_reads_are_noops_with_byte_leftover() {
        let mut cursor = Cursor::new([0xaa]);
        let mut reader = Reader::new(&mut cursor);
        assert!(!reader.try_end().unwrap());

        let mut empty = [];
        assert!(reader.read_bytes(0, &mut empty, Order::Msb0).is_ok());

        let mut empty_const = [];
        assert!(
            reader
                .read_bytes_const::<0>(&mut empty_const, Order::Msb0)
                .is_ok()
        );
        assert!(
            reader
                .read_bytes_const_into::<0>(&mut empty_const, Order::Msb0)
                .is_ok()
        );
        assert!(matches!(reader.leftover, Some(Leftover::Byte(0xaa))));
    }

    #[test]
    fn short_byte_destinations_return_an_error() {
        let mut cursor = Cursor::new([0xaa, 0xbb]);
        let mut reader = Reader::new(&mut cursor);
        let mut buf = [0; 1];

        let result = reader.read_bytes(2, &mut buf, Order::Msb0);

        assert!(matches!(result, Err(DekuError::InvalidParam(_))));
    }

    #[test]
    #[cfg(feature = "bits")]
    fn wide_reads_consume_lookahead_and_preserve_trailing_bits() {
        let mut reader = Reader::new(Cursor::new(hex!("fedcba9876543210")));
        assert!(!reader.try_end().unwrap());
        assert_eq!(
            reader.read_bits_uint_msb0(57).unwrap(),
            0xfedc_ba98_7654_3210u64 >> 7
        );
        assert_eq!(reader.read_bits_uint_msb0(7).unwrap(), 0x10);
        assert_eq!(reader.bits_read, 64);

        let mut reader = Reader::new(Cursor::new(hex!("0123456789abcdefab")));
        assert_eq!(reader.read_bits_uint_msb0(4).unwrap(), 0);
        assert_eq!(
            reader.read_bits_uint_msb0_const::<64>().unwrap(),
            0x1234_5678_9abc_defa
        );
        assert_eq!(reader.read_bits_uint_msb0(4).unwrap(), 0xb);
        assert_eq!(reader.bits_read, 72);
    }

    #[test]
    #[cfg(feature = "bits")]
    fn wide_reads_distinguish_short_input_from_io_errors() {
        let mut reader = Reader::new(Cursor::new([0; 7]));
        assert_eq!(
            reader.read_bits_uint_msb0(57),
            Err(DekuError::Incomplete(NeedSize::new(57)))
        );
        let mut reader = Reader::new(ErrorReader {
            kind: ErrorKind::Other,
        });
        assert_eq!(
            reader.read_bits_uint_msb0_const::<64>(),
            Err(DekuError::Io(ErrorKind::Other))
        );
    }

    #[test]
    #[cfg(feature = "bits")]
    fn bit_reads_propagate_arbitrary_io_errors() {
        for order in [Order::Msb0, Order::Lsb0] {
            let mut reader = Reader::new(ErrorReader {
                kind: ErrorKind::Other,
            });
            let mut bytes = [0u8; 1];
            let mut bits = BitSliceMut::<u8, Msb0>::from_slice(&mut bytes);

            let result = reader.read_bits_into(&mut bits, order);

            assert_eq!(result, Err(DekuError::Io(ErrorKind::Other)));
        }
    }

    fn assert_io_error<T>(label: &str, result: Result<T, DekuError>, expected: ErrorKind) {
        match result {
            Err(DekuError::Io(actual)) => assert_eq!(actual, expected, "{label}"),
            Err(error) => panic!("{label}: unexpected error {error:?}"),
            Ok(_) => panic!("{label}: expected an I/O error"),
        }
    }

    #[test]
    #[cfg(all(feature = "alloc", feature = "bits"))]
    fn test_try_end() {
        let input = hex!("aabb");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        assert!(!reader.try_end().unwrap());
        let mut buf = [0; 2];
        let _ = reader.read_bytes_const::<2>(&mut buf, Order::Lsb0).unwrap();
        assert!(reader.try_end().unwrap());
        assert_eq!(reader.bits_read, 8 * 2);

        let input = hex!("aa");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        assert!(!reader.try_end().unwrap());
        let _ = reader.read_bits(4, Order::Lsb0).unwrap();
        assert!(!reader.try_end().unwrap());
        let _ = reader.read_bits(4, Order::Lsb0).unwrap();
        assert!(reader.try_end().unwrap());
        assert_eq!(reader.bits_read, 8);

        let input = hex!("aa");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        assert!(!reader.try_end().unwrap());
        let mut buf = [0; 1];
        let _ = reader.read_bytes(1, &mut buf, Order::Lsb0).unwrap();
        assert!(reader.try_end().unwrap());
        assert_eq!(reader.bits_read, 8);
    }

    #[test]
    #[cfg(all(feature = "alloc", feature = "bits"))]
    fn test_bits_less() {
        let input = hex!("aa");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let _ = reader.read_bits(1, Order::Lsb0);
        let _ = reader.read_bits(4, Order::Lsb0);
        let _ = reader.read_bits(3, Order::Lsb0);
    }

    #[test]
    fn test_inner() {
        let input = hex!("aabbcc");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let mut buf = [0; 1];
        let _ = reader.read_bytes(1, &mut buf, Order::Lsb0).unwrap();
        assert_eq!([0xaa], buf);
        assert_eq!(reader.bits_read, 8);
    }

    #[test]
    fn test_into_inner() {
        let mut reader = Reader::new(Cursor::new(hex!("aabb")));
        let mut buf = [0; 1];
        reader.read_bytes(1, &mut buf, Order::Msb0).unwrap();

        let mut inner = reader.into_inner();
        inner.read_exact(&mut buf).unwrap();
        assert_eq!([0xbb], buf);
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_byte_leftover_rest() {
        let mut reader = Reader::new(Cursor::new(hex!("aabb")));
        assert!(!reader.try_end().unwrap());
        assert_eq!(
            reader.rest(),
            vec![true, false, true, false, true, false, true, false]
        );
    }

    #[test]
    fn test_non_eof_errors_are_preserved() {
        let error_kind = ErrorKind::PermissionDenied;

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        assert_io_error(
            "read_bytes",
            reader.read_bytes(1, &mut [0], Order::Msb0),
            error_kind,
        );

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        assert_io_error(
            "read_bytes_const",
            reader.read_bytes_const::<1>(&mut [0], Order::Msb0),
            error_kind,
        );

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        assert_io_error(
            "read_bytes_const_into",
            reader.read_bytes_const_into::<1>(&mut [0], Order::Msb0),
            error_kind,
        );

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        reader.leftover = Some(Leftover::Byte(0xaa));
        assert_io_error(
            "read_bytes_leftover",
            reader.read_bytes(2, &mut [0; 2], Order::Msb0),
            error_kind,
        );

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        reader.leftover = Some(Leftover::Byte(0xaa));
        assert_io_error(
            "read_bytes_const_leftover",
            reader.read_bytes_const::<2>(&mut [0; 2], Order::Msb0),
            error_kind,
        );

        let mut reader = Reader::new(ErrorReader { kind: error_kind });
        reader.leftover = Some(Leftover::Byte(0xaa));
        assert_io_error(
            "read_bytes_const_into_leftover",
            reader.read_bytes_const_into::<2>(&mut [0; 2], Order::Msb0),
            error_kind,
        );

        #[cfg(feature = "bits")]
        {
            for order in [Order::Lsb0, Order::Msb0] {
                let mut reader = Reader::new(ErrorReader { kind: error_kind });
                let mut byte = [0u8; 1];
                let mut bits = BitSliceMut::<u8, Msb0>::from_slice(&mut byte);
                let label = match order {
                    Order::Lsb0 => "read_bits_into_lsb0",
                    Order::Msb0 => "read_bits_into_msb0",
                };
                let mut target = bits.subslice(0, 1);
                assert_io_error(label, reader.read_bits_into(&mut target, order), error_kind);

                let mut reader = Reader::new(ErrorReader { kind: error_kind });
                let mut byte = [0u8; 1];
                let mut bits = BitSliceMut::<u8, Msb0>::from_slice(&mut byte);
                let label = match order {
                    Order::Lsb0 => "read_bits_into_full_byte_lsb0",
                    Order::Msb0 => "read_bits_into_full_byte_msb0",
                };
                let mut target = bits.subslice(0, 8);
                assert_io_error(label, reader.read_bits_into(&mut target, order), error_kind);
            }

            let mut reader = Reader::new(ErrorReader { kind: error_kind });
            assert_io_error(
                "read_bits_uint_msb0",
                reader.read_bits_uint_msb0(1),
                error_kind,
            );
        }
    }

    #[test]
    #[cfg(all(feature = "alloc", not(feature = "bits")))]
    fn test_rest_without_bits_is_empty() {
        let mut reader = Reader::new(Cursor::new([0xaa]));
        assert!(reader.rest().is_empty());
    }

    #[test]
    #[cfg(not(feature = "bits"))]
    fn test_skip_bits_without_bits_returns_error() {
        let mut reader = Reader::new(Cursor::new([]));
        assert!(matches!(
            reader.skip_bits(1, Order::Msb0),
            Err(DekuError::InvalidParam(_))
        ));
    }

    #[test]
    fn test_byte_read_eof_is_incomplete() {
        let mut reader = Reader::new(Cursor::new([]));
        assert_need_eight(reader.read_bytes(1, &mut [0], Order::Msb0));

        let mut reader = Reader::new(Cursor::new([]));
        assert_need_eight(reader.read_bytes_const::<1>(&mut [0], Order::Msb0));

        let mut reader = Reader::new(Cursor::new([]));
        assert_need_eight(reader.read_bytes_const_into::<1>(&mut [0], Order::Msb0));
    }

    #[test]
    #[cfg(feature = "bits")]
    fn test_bits_into_consumes_cached_bits_in_each_order() {
        for order in [Order::Lsb0, Order::Msb0] {
            let mut reader = Reader::new(Cursor::new([]));
            reader.leftover = Some(Leftover::Bits(
                [true, false, true, false, true, false, true, false]
                    .as_slice()
                    .into(),
            ));

            let mut dst_bytes = [0u8; 1];
            {
                let mut dst = BitSliceMut::<u8, Msb0>::from_slice(&mut dst_bytes);
                let mut target = dst.subslice(0, 3);
                reader.read_bits_into(&mut target, order).unwrap();
            }

            match order {
                Order::Lsb0 => {
                    assert_bit_values(
                        BitSlice::<u8, Msb0>::from_slice(&dst_bytes).subslice(0, 3),
                        &[false, true, false],
                    );
                    let Some(Leftover::Bits(bits)) = reader.leftover else {
                        panic!("expected cached bits");
                    };
                    assert_bit_values(bits.as_bitslice(), &[true, false, true, false, true]);
                }
                Order::Msb0 => {
                    assert_bit_values(
                        BitSlice::<u8, Msb0>::from_slice(&dst_bytes).subslice(0, 3),
                        &[true, false, true],
                    );
                    let Some(Leftover::Bits(bits)) = reader.leftover else {
                        panic!("expected cached bits");
                    };
                    assert_bit_values(bits.as_bitslice(), &[false, true, false, true, false]);
                }
            }
            assert_eq!(reader.bits_read, 3);
        }

        let mut reader = Reader::new(Cursor::new([]));
        reader.leftover = Some(Leftover::Bits(
            [true, false, true, false, true, false, true, false]
                .as_slice()
                .into(),
        ));
        let mut dst_bytes = [0u8; 1];
        {
            let mut dst = BitSliceMut::<u8, Msb0>::from_slice(&mut dst_bytes);
            reader.read_bits_into(&mut dst, Order::Msb0).unwrap();
        }
        assert_bit_values(
            BitSlice::<u8, Msb0>::from_slice(&dst_bytes),
            &[true, false, true, false, true, false, true, false],
        );
        assert!(reader.leftover.is_none());
        assert_eq!(reader.bits_read, 8);
    }

    #[cfg(feature = "bits")]
    #[rstest(bits, case::full_byte(8), case::partial_byte(3))]
    fn test_bits_into_reports_incomplete_at_eof(bits: usize) {
        for order in [Order::Lsb0, Order::Msb0] {
            let mut reader = Reader::new(Cursor::new([]));
            let mut dst_bytes = [0u8; 1];
            let mut dst = BitSliceMut::<u8, Msb0>::from_slice(&mut dst_bytes);
            let mut target = dst.subslice(0, bits);
            let result = reader.read_bits_into(&mut target, order);
            assert!(matches!(
                result,
                Err(DekuError::Incomplete(size)) if size == NeedSize::new(bits)
            ));
        }
    }

    #[test]
    #[cfg(feature = "bits")]
    fn test_bits_uint_msb0_consumes_a_cached_byte() {
        let mut reader = Reader::new(Cursor::new([]));
        reader.leftover = Some(Leftover::Byte(0xab));

        assert_eq!(reader.read_bits_uint_msb0(4).unwrap(), 0x0a);
        assert_eq!(reader.read_bits_uint_msb0(4).unwrap(), 0x0b);
        assert!(reader.leftover.is_none());
        assert_eq!(reader.bits_read, 8);
    }

    fn set_leftover_byte<R: Read + Seek>(reader: &mut Reader<R>) {
        reader.leftover = Some(Leftover::Byte(0xaa));
    }

    #[cfg(feature = "bits")]
    fn set_leftover_bits<R: Read + Seek>(reader: &mut Reader<R>) {
        reader.leftover = Some(Leftover::Bits([true, false, true, false].as_slice().into()));
    }

    #[cfg(feature = "bits")]
    #[rstest(
        order,
        expected,
        case::msb0(Order::Msb0, 0xab),
        case::lsb0(Order::Lsb0, 0xca)
    )]
    fn test_byte_reads_from_cached_bits(order: Order, expected: u8) {
        let mut reader = Reader::new(Cursor::new([0xbc]));
        set_leftover_bits(&mut reader);

        let mut buf = [0u8; 1];
        let _ = reader.read_bytes(1, &mut buf, order).unwrap();
        assert_eq!(buf, [expected]);
        assert_eq!(reader.bits_read, 8);

        let mut reader = Reader::new(Cursor::new([0xbc]));
        set_leftover_bits(&mut reader);
        let mut buf = [0u8; 1];
        let _ = reader.read_bytes_const::<1>(&mut buf, order).unwrap();
        assert_eq!(buf, [expected]);
        assert_eq!(reader.bits_read, 8);

        let mut reader = Reader::new(Cursor::new([0xbc]));
        set_leftover_bits(&mut reader);
        let mut buf = [0u8; 1];
        reader.read_bytes_const_into::<1>(&mut buf, order).unwrap();
        assert_eq!(buf, [expected]);
        assert_eq!(reader.bits_read, 8);
    }

    #[test]
    fn test_byte_leftover_eof_is_incomplete() {
        let mut reader = Reader::new(Cursor::new([]));
        set_leftover_byte(&mut reader);
        assert_need_eight(reader.read_bytes(2, &mut [0; 2], Order::Msb0));

        let mut reader = Reader::new(Cursor::new([]));
        set_leftover_byte(&mut reader);
        assert_need_eight(reader.read_bytes_const::<2>(&mut [0; 2], Order::Msb0));

        let mut reader = Reader::new(Cursor::new([]));
        set_leftover_byte(&mut reader);
        assert_need_eight(reader.read_bytes_const_into::<2>(&mut [0; 2], Order::Msb0));
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_bit_order() {
        // Lsb0 one byte
        let input = hex!("ab");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // b
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));
        // a
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));

        // Msb0 one byte
        let input = hex!("ab");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // a
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));
        // b
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));

        // Lsb0 two bytes
        let input = hex!("abcd");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // b
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));
        // a
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));
        // d
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 1]));
        // c
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0]));

        // Msb0 two byte
        let input = hex!("abcd");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // a
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));
        // b
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));
        // c
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0]));
        // d
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 1]));

        // split order two bytes, lsb first
        let input = hex!("abcd");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // b
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));
        // a
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));
        // c
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0]));
        // d
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 1]));

        // split order two bytes, msb first
        let input = hex!("abcd");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        // a
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0]));
        // b
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));
        // d
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 1]));
        // c
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0]));

        let input = hex!("ab");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let bits = reader.read_bits(1, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1]));
        let bits = reader.read_bits(3, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 0, 1, 0]));
        // b
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 1]));

        // 10101011
        //        |
        // |||
        //    ||||
        let input = hex!("ab");
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let bits = reader.read_bits(1, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1]));
        let bits = reader.read_bits(3, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1]));
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 0, 1, 0, 1]));
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_direct_bit_reads() {
        let input = hex!("abcd");
        let mut reader = Reader::new(Cursor::new(input));
        assert_eq!(reader.read_bits(0, Order::Msb0).unwrap(), Some(bitvec![]));
        let bits = reader.read_bits(8, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0, 1, 1]));
        let bits = reader.read_bits(8, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0, 1, 1, 0, 1]));

        let mut reader = Reader::new(Cursor::new(input));
        let bits = reader.read_bits(12, Order::Msb0).unwrap();
        assert_eq!(
            bits,
            Some(bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0, 1, 1, 1, 1, 0, 0])
        );
        let bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 1]));

        let mut reader = Reader::new(Cursor::new(input));
        let bits = reader.read_bits(16, Order::Lsb0).unwrap();
        assert_eq!(
            bits,
            Some(bitvec![u8, Msb0; 1, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 1, 0, 1, 1])
        );

        let mut reader = Reader::new(Cursor::new(input));
        let bits = reader.read_bits(12, Order::Lsb0).unwrap();
        assert_eq!(
            bits,
            Some(bitvec![u8, Msb0; 1, 1, 0, 1, 1, 0, 1, 0, 1, 0, 1, 1])
        );
        let bits = reader.read_bits(4, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1, 1, 0, 0]));
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_long_unaligned_bytes_read() {
        use alloc::vec;

        let input = vec![0xff; 0xff * 2];
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);

        // read 1 bits to make this unaligned
        let bits = reader.read_bits(1, Order::Lsb0).unwrap();
        assert_eq!(bits, Some(bitvec![u8, Msb0; 1]));
        // Now, read the bytes
        let mut out = vec![0x00; 0xff * 2];
        // doesn't crash
        let _ = reader.read_bytes(0xfe * 2, &mut out, Order::Lsb0).unwrap();
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_regression_msb0() {
        // 0110_0100b, 0010_0000b

        let input = [0x64, 0x20];
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        reader.leftover = Some(Leftover::Bits([true, false].as_slice().into()));
        let bits = reader.read_bits(17, Order::Msb0).unwrap();
        assert_eq!(
            bits,
            //                     |left|first                |last                |
            Some(bitvec![u8, Msb0; 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        );
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_regression_lsb0() {
        // 0110_0100b, 0010_0000b
        let input = [0x64, 0x20];
        let mut cursor = Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        reader.leftover = Some(Leftover::Bits([true, false].as_slice().into()));
        let bits = reader.read_bits(17, Order::Lsb0).unwrap();
        assert_eq!(
            bits,
            //                     |first               |last                   |left|
            Some(bitvec![u8, Msb0; 0, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 0, 0, 1, 0])
        );
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    // Issue #678
    fn test_regression_stream_position() {
        use alloc::vec;

        let input = vec![0x0F, 0xFF, 0xF0];
        let mut reader = Reader::new(Cursor::new(&input));

        let first_bits = reader.read_bits(4, Order::Msb0).unwrap();
        assert_eq!(first_bits, Some(bitvec!(u8, Msb0; 0, 0, 0, 0)));

        let pos = reader.stream_position().unwrap();
        assert_eq!(pos, 1);

        let second_bits = reader.read_bits(16, Order::Msb0).unwrap();
        assert_eq!(
            second_bits,
            Some(bitvec![u8, Msb0; 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1])
        );
    }

    #[cfg(feature = "alloc")]
    fn __helper_read_bytes_and_assert(
        reader: &mut Reader<Cursor<&[u8]>>,
        expected_slice: &[u8],
        expected_bytes_read: u64,
        expected_bits_read: u64,
    ) {
        let mut target_buffer = [0u8; 10];
        reader
            .read_bytes(10, &mut target_buffer, Order::Msb0)
            .unwrap();
        let mut expected_position = expected_bytes_read;
        if expected_bits_read != 0 {
            expected_position += 1;
        }

        assert_eq!(&target_buffer[0..10], expected_slice, "Data mismatch.");
        assert_eq!(
            reader.bits_read,
            (8 * expected_bytes_read + expected_bits_read) as usize,
            "bits_read mismatch."
        );
        assert_eq!(
            reader.inner.stream_position().unwrap(),
            expected_position,
            "Inner position mismatch."
        );
        assert_eq!(
            reader.stream_position().unwrap(),
            expected_position,
            "Outer position mismatch."
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn test_seek_simple_cases() {
        let input = (0..42).collect::<Vec<u8>>();
        let mut reader = Reader::new(Cursor::new(&input[..]));

        __helper_read_bytes_and_assert(&mut reader, &input[0..10], 10, 0);

        // This is to check that the internal call to seek from calling stream_position did not screw things up.
        __helper_read_bytes_and_assert(&mut reader, &input[10..20], 20, 0);

        reader.seek(SeekFrom::Start(0)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[0..10], 10, 0);

        reader.seek(SeekFrom::End(-12)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[30..40], 40, 0);

        reader.seek(SeekFrom::Start(5)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[5..15], 15, 0);

        reader.seek(SeekFrom::Current(10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[25..35], 35, 0);

        reader.seek(SeekFrom::Current(-10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[25..35], 35, 0);
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn test_seek_byte_leftover() {
        let input = (0..42).collect::<Vec<u8>>();
        let mut reader = Reader::new(Cursor::new(&input[..]));

        fn __helper_make_leftover_byte(reader: &mut Reader<Cursor<&[u8]>>) {
            let mut by = [0; 1];
            reader.read_bytes(1, &mut by, Order::Msb0).unwrap();
            reader.leftover = Some(Leftover::Byte(by[0]));
            reader.bits_read -= 8;
        }

        __helper_make_leftover_byte(&mut reader);
        __helper_read_bytes_and_assert(&mut reader, &input[0..10], 10, 0);

        __helper_make_leftover_byte(&mut reader);
        __helper_read_bytes_and_assert(&mut reader, &input[10..20], 20, 0);

        __helper_make_leftover_byte(&mut reader);
        reader.seek(SeekFrom::Start(0)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[0..10], 10, 0);

        __helper_make_leftover_byte(&mut reader);
        reader.seek(SeekFrom::End(-12)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[30..40], 40, 0);

        __helper_make_leftover_byte(&mut reader);
        reader.seek(SeekFrom::Start(5)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[5..15], 15, 0);

        __helper_make_leftover_byte(&mut reader);
        reader.seek(SeekFrom::Current(10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[25..35], 35, 0);

        __helper_make_leftover_byte(&mut reader);
        reader.seek(SeekFrom::Current(-10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[25..35], 35, 0);
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    fn test_seek_bit_leftover() {
        let input = (0..42).collect::<Vec<u8>>();
        let mut reader = Reader::new(Cursor::new(&input[..]));

        fn __helper_assert_leftover(reader: &Reader<Cursor<&[u8]>>, expected: Option<usize>) {
            match &reader.leftover {
                Some(Leftover::Byte(_)) => panic!("Unexpected leftover byte."),
                Some(Leftover::Bits(x)) => assert_eq!(
                    Some(x.len()),
                    expected,
                    "Unexpected number of leftover bits."
                ),
                None => assert_eq!(
                    None, expected,
                    "No leftover even though there should be one."
                ),
            }
        }

        // We read 2 bits in the beginning. This effectively means all other bytes will be "shifted"
        // by 2 bits (at least as long as they're < 64, which the test input is).
        // We then assert that there is still 6 leftover bits after every applicable read.
        let input_x4 = input.iter().map(|x| x * 4).collect::<Vec<u8>>();

        reader.read_bits(2, Order::Msb0).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input_x4[0..10], 10, 2);
        __helper_assert_leftover(&reader, Some(6));

        __helper_read_bytes_and_assert(&mut reader, &input_x4[10..20], 20, 2);
        __helper_assert_leftover(&reader, Some(6));

        reader.seek(SeekFrom::Start(0)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[0..10], 10, 0);
        __helper_assert_leftover(&reader, None);

        reader.read_bits(2, Order::Msb0).unwrap();
        reader.seek(SeekFrom::End(-12)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[30..40], 40, 0);
        __helper_assert_leftover(&reader, None);

        reader.read_bits(2, Order::Msb0).unwrap();
        reader.seek(SeekFrom::Start(5)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input[5..15], 15, 0);
        __helper_assert_leftover(&reader, None);

        reader.read_bits(2, Order::Msb0).unwrap();
        reader.seek(SeekFrom::Current(10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input_x4[25..35], 35, 2);
        __helper_assert_leftover(&reader, Some(6));

        reader.seek(SeekFrom::Current(-10)).unwrap();
        __helper_read_bytes_and_assert(&mut reader, &input_x4[25..35], 35, 2);
        __helper_assert_leftover(&reader, Some(6));
    }
}
