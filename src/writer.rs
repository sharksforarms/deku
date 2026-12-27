//! Writer for writer functions

#[cfg(feature = "bits")]
use crate::{BoundedBitVec, bitvec::*};
use no_std_io::io::{Seek, SeekFrom, Write};

#[cfg(feature = "logging")]
use log;

use crate::ctx::Order;

use crate::DekuError;

#[cfg(feature = "bits")]
const fn bits_of<T>() -> usize {
    core::mem::size_of::<T>().saturating_mul(<u8>::BITS as usize)
}

/// Errors unless `value` fits in `bits` bits.
///
/// The derive calls this per field before composing a run into one write. Two
/// comparisons, so it inlines and folds away where a field fills its type.
///
/// `ORDERED` picks the wording: `DekuWriter<(Endian, BitSize, Order)>` omits the
/// second "bit" that `DekuWriter<(Endian, BitSize)>` includes. Unify those two and
/// this parameter goes away.
#[cfg(feature = "bits")]
#[inline]
pub fn check_bit_size<const ORDERED: bool>(value: u64, bits: usize) -> Result<(), DekuError> {
    if bits >= u64::BITS as usize || (value >> bits) == 0 {
        return Ok(());
    }
    Err(bit_size_error::<ORDERED>(value, bits))
}

/// Cold path of [`check_bit_size`], out of line so the check inlines.
#[cfg(feature = "bits")]
#[cold]
#[inline(never)]
fn bit_size_error<const ORDERED: bool>(value: u64, bits: usize) -> DekuError {
    // Bits `value` occupies, which is what the per-field writes report.
    let significant = (u64::BITS - value.leading_zeros()) as usize;
    if ORDERED {
        crate::deku_error!(
            DekuError::InvalidParam,
            "bit size of input is larger than requested size",
            "{} exceeds {}",
            significant,
            bits
        )
    } else {
        crate::deku_error!(
            DekuError::InvalidParam,
            "bit size of input is larger than bit requested size",
            "{} exceeds {}",
            significant,
            bits
        )
    }
}

/// A byte that a change of bit order filled from both ends. `Msb0` bits fill
/// it from the top and `Lsb0` bits from the bottom, as the reader reads them.
#[cfg(feature = "bits")]
#[derive(Debug, Clone, Copy)]
struct SplitByte {
    /// The bits written so far.
    byte: u8,
    /// The lowest free bit, where bit 0 is the least significant.
    low: u8,
    /// One above the highest free bit.
    high: u8,
}

#[cfg(feature = "bits")]
impl SplitByte {
    /// The byte that `leftover` starts, with its free bits on the other side.
    fn from_leftover((bits, order): &(BoundedBitVec<[u8; 1], Msb0>, Order)) -> Self {
        debug_assert!(!bits.is_empty() && !bits.is_full());
        let len = bits.len() as u8;
        let value: u8 = bits.as_bitslice().load_be();
        match order {
            Order::Msb0 => Self {
                byte: value << (8 - len),
                low: 0,
                high: 8 - len,
            },
            Order::Lsb0 => Self {
                byte: value,
                low: len,
                high: 8,
            },
        }
    }

    fn free(&self) -> usize {
        usize::from(self.high - self.low)
    }

    /// Writes `bit` at the top of the free bits.
    fn push_msb0(&mut self, bit: bool) {
        self.high -= 1;
        self.byte |= u8::from(bit) << self.high;
    }

    /// Writes `bit` at the bottom of the free bits.
    fn push_lsb0(&mut self, bit: bool) {
        self.byte |= u8::from(bit) << self.low;
        self.low += 1;
    }
}

/// Container to use with `from_reader`
pub struct Writer<W: Write + Seek> {
    pub(crate) inner: W,
    /// Leftover bits
    #[cfg(feature = "bits")]
    pub leftover: (BoundedBitVec<[u8; 1], Msb0>, Order),
    /// A byte that a change of bit order left partly written.
    ///
    /// While it is set, `leftover` holds the whole byte as `Lsb0`. The fast paths
    /// refuse a pending `Lsb0` byte, so they do not need to look at this field.
    #[cfg(feature = "bits")]
    split: Option<SplitByte>,
    /// The `bits_written` at which `write_bytes_order` last moved the leftover
    /// after whole bytes, or `usize::MAX`. While this is equal to `bits_written`, a
    /// change of bit order does not split the byte.
    #[cfg(feature = "bits")]
    leftover_moved_at: usize,
    /// Total bits written
    pub bits_written: usize,
}

impl<W: Write + Seek> Seek for Writer<W> {
    fn seek(&mut self, pos: SeekFrom) -> no_std_io::io::Result<u64> {
        #[cfg(feature = "logging")]
        log::trace!("seek: {pos:?}");

        #[cfg(feature = "bits")]
        if pos != SeekFrom::Current(0) && !self.is_aligned() {
            return self.seek_inside_a_byte(pos);
        }

        self.inner.seek(pos)
    }
}

impl<W: Write + Seek> Writer<W> {
    /// Create a new `Writer`
    #[inline]
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            #[cfg(feature = "bits")]
            leftover: (BoundedBitVec::new(), Order::Msb0),
            #[cfg(feature = "bits")]
            split: None,
            #[cfg(feature = "bits")]
            leftover_moved_at: usize::MAX,
            bits_written: 0,
        }
    }

    /// Seeks where bits wait to be written: writes their byte with its free bits
    /// as zero, then seeks. As in the reader, a seek from the current position
    /// keeps the place inside the byte, and any other seek goes to its start.
    #[cfg(feature = "bits")]
    #[cold]
    #[inline(never)]
    fn seek_inside_a_byte(&mut self, pos: SeekFrom) -> no_std_io::io::Result<u64> {
        let (len, order) = (self.leftover.0.len(), self.leftover.1);
        let split = self.split;
        self.finalize()?;

        let SeekFrom::Current(offset) = pos else {
            return self.inner.seek(pos);
        };
        // The write of the byte went one byte forward.
        let position = self.inner.seek(SeekFrom::Current(offset - 1))?;
        self.leftover = (BoundedBitVec::from_msb0_byte(0, len), order);
        self.split = split.map(|split| SplitByte { byte: 0, ..split });
        Ok(position)
    }

    /// Return the unused bits
    #[inline]
    #[cfg(all(feature = "bits", feature = "alloc"))]
    pub fn rest(&mut self) -> alloc::vec::Vec<bool> {
        self.leftover.0.as_bitslice().iter().by_vals().collect()
    }

    /// Writes the low `amt` bits (`1..=64`) of `value`, most-significant-bit
    /// first. The integer mirror of `Reader::read_bits_uint_msb0`.
    ///
    /// Public because the derive calls it to write a run of contiguous
    /// big-endian `Msb0` bit-fields in one go.
    ///
    /// A pending `Lsb0` leftover cannot be spliced onto by the integer path, so
    /// that case falls back to [`Writer::write_bits_uint_fields`]. It happens when
    /// a struct written `Lsb0` is followed by one written `Msb0`.
    ///
    /// Equivalent to `write_bits_order(.., Order::Msb0)` over the same bits, but
    /// the value never becomes a `BitSlice`: whole bytes leave in one `write_all`
    /// instead of one call per byte, and the leftover is a byte and a length
    /// rather than a `BoundedBitVec` rebuilt bit by bit.
    #[inline]
    #[cfg(feature = "bits")]
    pub fn write_bits_uint_msb0(&mut self, value: u64, amt: usize) -> Result<(), DekuError> {
        debug_assert!((1..=64).contains(&amt));

        // A partial `Lsb0` byte cannot be spliced onto here: callers must check
        // `can_write_bits_uint_msb0` and use `write_bits_uint_fields` instead. An
        // empty leftover is already `Msb0`, so there is no flag to reset.
        debug_assert!(self.can_write_bits_uint_msb0());

        let (lead, lead_len) = self.leftover.0.as_msb0_byte();
        // Leftover bits first, then the value's low `amt` bits: at most 7 + 64.
        let mut acc: u128 = if lead_len == 0 {
            0
        } else {
            u128::from(lead >> (8 - lead_len))
        };
        acc = (acc << amt) | u128::from(value & (u64::MAX >> (64 - amt)));
        let have = lead_len + amt;

        let whole = have / 8;
        let rest = have % 8;
        if whole != 0 {
            // The low `whole` bytes of the big-endian bytes, with no loop of
            // shifts for the compiler to keep or unroll.
            let bytes = (acc >> rest).to_be_bytes();
            self.inner.write_all(&bytes[bytes.len() - whole..])?;
            self.bits_written += whole * 8;
        }

        if rest == 0 {
            self.leftover.0.clear();
        } else {
            let tail = (acc & ((1u128 << rest) - 1)) as u8;
            self.leftover.0 = BoundedBitVec::from_msb0_byte(tail << (8 - rest), rest);
        }
        self.leftover.1 = Order::Msb0;
        Ok(())
    }

    /// Whether [`Writer::write_bits_uint_msb0`] can serve the next write.
    ///
    /// False only with a partial `Lsb0` byte pending, where one batched write is
    /// not equivalent to the per-field writes it would replace.
    #[inline]
    #[cfg(feature = "bits")]
    pub fn can_write_bits_uint_msb0(&self) -> bool {
        self.leftover.1 == Order::Msb0 || self.leftover.0.is_empty()
    }

    /// Writes the fields packed into `value` one at a time through the general bit
    /// path, `widths` giving each field's width most-significant first.
    ///
    /// The per-field equivalent of [`Writer::write_bits_uint_msb0`], for when
    /// [`Writer::can_write_bits_uint_msb0`] is false. One call rather than one per
    /// field, so the branch the derive emits for it stays small.
    #[cfg(feature = "bits")]
    pub fn write_bits_uint_fields(
        &mut self,
        value: u64,
        widths: &[usize],
    ) -> Result<(), DekuError> {
        let total: usize = widths.iter().sum();
        debug_assert!((1..=64).contains(&total));

        let mut consumed = 0usize;
        for &amt in widths {
            let shift = total - consumed - amt;
            let mask = if amt >= u64::BITS as usize {
                u64::MAX
            } else {
                (1u64 << amt) - 1
            };
            // Left-align so an `Msb0` view reads the bits most-significant first.
            let bytes = (((value >> shift) & mask) << (u64::BITS as usize - amt)).to_be_bytes();
            self.write_bits_order(&bytes.view_bits::<Msb0>()[..amt], Order::Msb0)?;
            consumed += amt;
        }
        Ok(())
    }

    #[cfg(feature = "bits")]
    fn write_bits_order_msb_msb(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        assert_eq!(self.leftover.1, Order::Msb0);
        assert_eq!(order, Order::Msb0);

        debug_assert!(self.leftover.0.len() < self.leftover.0.capacity());

        let mut leftover = (BoundedBitVec::new(), Order::Msb0);
        core::mem::swap(&mut self.leftover, &mut leftover);

        let rest = if leftover.0.is_empty() {
            (bits, order)
        } else {
            debug_assert!(leftover.0.capacity() >= leftover.0.len());
            let complement = leftover.0.capacity() - leftover.0.len();
            let complement = core::cmp::min(complement, bits.len());
            let (complement, rest) = bits.split_at(complement);
            let (first, complement, rest) = (
                (leftover.0.as_bitslice(), leftover.1),
                (complement, order),
                (rest, order),
            );

            self.leftover.0.extend_from_bitslice(first.0);
            self.leftover.0.extend_from_bitslice(complement.0);

            debug_assert!(self.leftover.0.is_full() || rest.0.is_empty());

            if self.leftover.0.is_full() {
                self.inner.write_all(self.leftover.0.as_raw_slice())?;
                self.bits_written += self.leftover.0.len();
                self.leftover = (BoundedBitVec::new(), Order::Msb0);
            }
            rest
        };

        let iter = rest.0.chunks_exact(bits_of::<u8>());
        let remainder = iter.remainder();
        for byte in iter {
            self.inner.write_all(&[byte.load_be()])?;
        }

        self.bits_written += rest.0.len() - remainder.len();
        debug_assert!(self.leftover.0.len() + remainder.len() <= self.leftover.0.capacity());
        self.leftover.0.extend_from_bitslice(remainder);
        self.leftover.1 = order;
        Ok(())
    }

    #[cfg(feature = "bits")]
    fn write_bits_order_msb_lsb(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        assert_eq!(self.leftover.1, Order::Msb0);
        assert_eq!(order, Order::Lsb0);

        debug_assert!(self.leftover.0.len() < self.leftover.0.capacity());

        let mut leftover = (BoundedBitVec::new(), Order::Msb0);
        core::mem::swap(&mut self.leftover, &mut leftover);

        let (first, complement, bulk, last) = if leftover.0.is_empty() {
            (
                (BitSlice::empty(), leftover.1),
                (BitSlice::empty(), order),
                (bits, order),
                (BitSlice::empty(), leftover.1),
            )
        } else {
            let remainder = bits.len() % leftover.0.capacity();
            let complement = leftover.0.capacity() - remainder;
            let complement = core::cmp::min(complement, leftover.0.len());
            let front = core::cmp::min(bits.len(), leftover.0.capacity() - complement);
            let (complement, rest) = leftover.0.as_bitslice().split_at(complement);
            let (front, back) = bits.split_at(front);
            (
                (complement, leftover.1),
                (front, order),
                (back, order),
                (rest, leftover.1),
            )
        };

        self.leftover.0.extend_from_bitslice(first.0);
        self.leftover.0.extend_from_bitslice(complement.0);

        if self.leftover.0.is_full() {
            self.inner.write_all(self.leftover.0.as_raw_slice())?;
            self.bits_written += self.leftover.0.len();
            self.leftover = (BoundedBitVec::new(), Order::Msb0);
        }

        let iter = bulk.0.chunks_exact(bits_of::<u8>());
        let remainder = iter.remainder();
        for byte in iter {
            self.inner.write_all(&[byte.load_be()])?;
        }
        self.bits_written += bulk.0.len() - remainder.len();

        debug_assert!(self.leftover.0.len() + remainder.len() <= self.leftover.0.capacity());
        let complement = leftover.0.capacity() - remainder.len();
        let complement = core::cmp::min(complement, last.0.len());
        let (complement, rest) = last.0.split_at(complement);
        self.leftover.0.extend_from_bitslice(remainder);
        self.leftover.0.extend_from_bitslice(complement);

        debug_assert!(self.leftover.0.is_full() || rest.is_empty());

        if self.leftover.0.is_full() {
            self.inner.write_all(self.leftover.0.as_raw_slice())?;
            self.bits_written += self.leftover.0.len();
            self.leftover = (BoundedBitVec::new(), Order::Msb0);
        }

        self.leftover.0.extend_from_bitslice(rest);
        self.leftover.1 = order;
        Ok(())
    }

    #[cfg(feature = "bits")]
    fn write_bits_order_lsb_msb(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        assert_eq!(self.leftover.1, Order::Lsb0);
        assert_eq!(order, Order::Msb0);

        debug_assert!(self.leftover.0.len() < self.leftover.0.capacity());

        let mut leftover = (BoundedBitVec::new(), Order::Msb0);
        core::mem::swap(&mut self.leftover, &mut leftover);

        let (first, complement, rest) = if leftover.0.is_empty() {
            (
                (bits, order),
                (BitSlice::empty(), leftover.1),
                (BitSlice::empty(), leftover.1),
            )
        } else {
            let remainder = bits.len() % leftover.0.capacity();
            let complement = leftover.0.capacity() - remainder;
            let complement = core::cmp::min(complement, leftover.0.len());
            let (complement, rest) = leftover.0.as_bitslice().split_at(complement);
            ((bits, order), (complement, leftover.1), (rest, leftover.1))
        };

        let iter = first.0.rchunks_exact(bits_of::<u8>());
        let remainder = iter.remainder();
        for byte in iter {
            self.inner.write_all(&[byte.load_be()])?;
        }

        self.bits_written += first.0.len() - remainder.len();
        debug_assert!(self.leftover.0.len() + remainder.len() <= self.leftover.0.capacity());

        self.leftover.0.extend_from_bitslice(remainder);
        self.leftover.0.extend_from_bitslice(complement.0);
        self.leftover.1 = order;

        debug_assert!(self.leftover.0.is_full() || rest.0.is_empty());

        if self.leftover.0.is_full() {
            self.inner.write_all(self.leftover.0.as_raw_slice())?;
            self.bits_written += self.leftover.0.len();
            self.leftover = (BoundedBitVec::new(), Order::Msb0);
        }

        self.leftover.0.extend_from_bitslice(rest.0);
        Ok(())
    }

    #[cfg(feature = "bits")]
    fn write_bits_order_lsb_lsb(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        assert_eq!(self.leftover.1, Order::Lsb0);
        assert_eq!(order, Order::Lsb0);

        debug_assert!(self.leftover.0.len() < self.leftover.0.capacity());

        let mut leftover = (BoundedBitVec::new(), Order::Msb0);
        core::mem::swap(&mut self.leftover, &mut leftover);

        let rest = if leftover.0.is_empty() {
            (bits, order)
        } else {
            let complement = leftover.0.capacity() - leftover.0.len();
            let complement = core::cmp::min(complement, bits.len());
            let (rest, complement) = bits.split_at(bits.len() - complement);
            let (first, complement, rest) = (
                (complement, order),
                (leftover.0.as_bitslice(), leftover.1),
                (rest, order),
            );

            self.leftover.0.extend_from_bitslice(first.0);
            self.leftover.0.extend_from_bitslice(complement.0);

            debug_assert!(self.leftover.0.is_full() || rest.0.is_empty());

            if self.leftover.0.is_full() {
                self.inner.write_all(self.leftover.0.as_raw_slice())?;
                self.bits_written += self.leftover.0.len();
                self.leftover = (BoundedBitVec::new(), Order::Msb0);
            }
            rest
        };

        let iter = rest.0.rchunks_exact(bits_of::<u8>());
        let remainder = iter.remainder();
        for byte in iter {
            self.inner.write_all(&[byte.load_be()])?;
        }

        self.bits_written += rest.0.len() - remainder.len();
        debug_assert!(self.leftover.0.len() + remainder.len() <= self.leftover.0.capacity());
        self.leftover.0.extend_from_bitslice(remainder);
        self.leftover.1 = order;
        Ok(())
    }

    /// Write all bits to `Writer` buffer if bits can fit into a byte buffer
    #[cfg(feature = "bits")]
    #[inline]
    pub fn write_bits_order(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        let order_changes = self.leftover.1 != order && !self.leftover.0.is_empty();
        let leftover_moved = self.leftover_moved_at == self.bits_written;
        if self.split.is_some() || (order_changes && !leftover_moved) {
            return self.write_bits_split(bits, order);
        }

        let result = match self.leftover.1 {
            Order::Msb0 => match order {
                Order::Msb0 => self.write_bits_order_msb_msb(bits, order),
                Order::Lsb0 => self.write_bits_order_msb_lsb(bits, order),
            },
            Order::Lsb0 => match order {
                Order::Msb0 => self.write_bits_order_lsb_msb(bits, order),
                Order::Lsb0 => self.write_bits_order_lsb_lsb(bits, order),
            },
        };

        // The paths above record `order` even with no bits left pending, but an
        // empty leftover has no order: left set, the flag steers the next write
        // into a `Lsb0` path, which emits whole bytes back to front. Reset it, so
        // every reader of the flag can take an empty leftover as `Msb0`.
        if self.leftover.0.is_empty() {
            self.leftover.1 = Order::Msb0;
        } else if leftover_moved {
            self.leftover_moved_at = self.bits_written;
        }

        result
    }

    /// Writes `bits` into a byte that a change of bit order splits, then the
    /// bits that do not fit through the usual paths.
    #[cfg(feature = "bits")]
    #[cold]
    #[inline(never)]
    fn write_bits_split(
        &mut self,
        bits: &BitSlice<u8, Msb0>,
        order: Order,
    ) -> Result<(), DekuError> {
        let mut split = match self.split.take() {
            Some(split) => split,
            None => SplitByte::from_leftover(&self.leftover),
        };
        self.leftover = (BoundedBitVec::new(), Order::Msb0);

        let used = core::cmp::min(split.free(), bits.len());
        let rest = match order {
            Order::Msb0 => {
                let (used, rest) = bits.split_at(used);
                used.iter().by_vals().for_each(|bit| split.push_msb0(bit));
                rest
            }
            // An `Lsb0` write puts its last bit, the least significant, first.
            Order::Lsb0 => {
                let (rest, used) = bits.split_at(bits.len() - used);
                used.iter()
                    .by_vals()
                    .rev()
                    .for_each(|bit| split.push_lsb0(bit));
                rest
            }
        };

        if split.free() != 0 {
            self.leftover = (BoundedBitVec::from_msb0_byte(split.byte, 8), Order::Lsb0);
            self.split = Some(split);
            return Ok(());
        }
        self.inner.write_all(&[split.byte])?;
        self.bits_written += 8;
        self.write_bits_order(rest, order)
    }

    /// Write all bits to `Writer` buffer if bits can fit into a byte buffer
    #[cfg(feature = "bits")]
    #[inline]
    pub fn write_bits(&mut self, bits: &BitSlice<u8, Msb0>) -> Result<(), DekuError> {
        self.write_bits_order(bits, Order::Msb0)
    }

    /// Whether no bits wait to be written, so that the next write starts on
    /// a byte boundary.
    #[inline]
    #[cfg(feature = "bits")]
    pub fn is_aligned(&self) -> bool {
        self.leftover.0.is_empty()
    }

    /// Write `buf` into `Writer`
    // The following inline(always) helps performance significantly
    #[inline(always)]
    pub fn write_bytes(&mut self, buf: &[u8]) -> Result<(), DekuError> {
        #[cfg(feature = "logging")]
        log::trace!("writing {} bytes", buf.len());

        #[cfg(feature = "bits")]
        if !self.leftover.0.is_empty() {
            #[cfg(feature = "logging")]
            log::trace!("leftover exists");

            // TODO: we could check here and only send the required bits to finish the byte?
            // (instead of sending the entire thing)
            self.write_bits(BitSlice::from_slice(buf))?;
        } else {
            if let Err(e) = self.inner.write_all(buf) {
                return Err(DekuError::Io(e.kind()));
            }
            self.bits_written += buf.len() * 8;
        }

        #[cfg(not(feature = "bits"))]
        {
            if let Err(e) = self.inner.write_all(buf) {
                return Err(DekuError::Io(e.kind()));
            }
            self.bits_written += buf.len() * 8;
        }

        Ok(())
    }

    /// Writes the whole bytes of an `Lsb0` integer.
    ///
    /// After `Lsb0` bits that end inside a byte, `buf` goes before those bits, as
    /// it always has. The reader does not read this back.
    #[inline(always)]
    pub(crate) fn write_bytes_order(&mut self, buf: &[u8], order: Order) -> Result<(), DekuError> {
        #[cfg(feature = "bits")]
        if order == Order::Lsb0
            && self.leftover.1 == Order::Lsb0
            && !self.leftover.0.is_empty()
            && self.split.is_none()
        {
            self.write_bits_order_lsb_msb(BitSlice::from_slice(buf), Order::Msb0)?;
            self.leftover_moved_at = self.bits_written;
            return Ok(());
        }
        #[cfg(not(feature = "bits"))]
        let _ = order;
        self.write_bytes(buf)
    }

    /// Write all remaining bits into `Writer`, adding empty bits to the end so that we can write
    /// into a byte buffer
    #[inline]
    pub fn finalize(&mut self) -> Result<(), DekuError> {
        #[cfg(feature = "bits")]
        {
            // Avoid passing an empty bit slice through the padding path.
            if self.leftover.0.is_empty() {
                self.leftover.1 = Order::Msb0;
                return Ok(());
            }
            let padded = bitarr!(u8, Msb0; 0; 8);
            if let Some(split) = self.split {
                return self.write_bits_order(&padded[..split.free()], Order::Msb0);
            }
            debug_assert!(self.leftover.0.len() < 8);
            let len = (8 - self.leftover.0.len()) % 8;
            self.write_bits_order(&padded[..len], self.leftover.1)?;
        }
        Ok(())
    }
}

#[cfg(all(feature = "std", feature = "bits"))]
#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use assert_hex::assert_eq_hex;
    use hexlit::hex;

    #[test]
    fn test_writer_bits() {
        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);

        let input = hex!("aa");
        writer.write_bytes(&input).unwrap();

        let bv = BitVec::<u8, Msb0>::from_slice(&[0xbb]);
        writer.write_bits(&bv).unwrap();

        let bv = bitvec![u8, Msb0; 1, 1, 1, 1];
        writer.write_bits(&bv).unwrap();
        let bv = bitvec![u8, Msb0; 0, 0, 0, 1];
        writer.write_bits(&bv).unwrap();

        let input = hex!("aa");
        writer.write_bytes(&input).unwrap();

        let bv = bitvec![u8, Msb0; 0, 0, 0, 1];
        writer.write_bits(&bv).unwrap();
        let bv = bitvec![u8, Msb0; 1, 1, 1, 1];
        writer.write_bits(&bv).unwrap();

        let bv = bitvec![u8, Msb0; 0, 0, 0, 1];
        writer.write_bits(&bv).unwrap();

        let input = hex!("aa");
        writer.write_bytes(&input).unwrap();

        let bv = bitvec![u8, Msb0; 1, 1, 1, 1];
        writer.write_bits(&bv).unwrap();

        assert_eq!(
            &mut out_buf.into_inner(),
            &mut vec![0xaa, 0xbb, 0xf1, 0xaa, 0x1f, 0x1a, 0xaf]
        );
    }

    /// A `Lsb0` write that ends on a byte boundary leaves no bits pending, so it
    /// must not steer the `Msb0` write that follows into the `Lsb0` path, which
    /// emits whole bytes back to front.
    #[test]
    fn test_msb0_after_byte_aligned_lsb0_is_not_reordered() {
        let mut stale = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut stale);
        writer
            .write_bits_order(&BitVec::<u8, Msb0>::from_slice(&[0x41]), Order::Lsb0)
            .unwrap();
        let pending = (writer.leftover.0.is_empty(), writer.leftover.1);
        writer
            .write_bits_order(&BitVec::<u8, Msb0>::from_slice(&[0xab, 0xcd]), Order::Msb0)
            .unwrap();
        writer.finalize().unwrap();

        // The same two writes on a writer that never saw `Lsb0`.
        let mut fresh = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut fresh);
        writer
            .write_bits_order(&BitVec::<u8, Msb0>::from_slice(&[0x41]), Order::Msb0)
            .unwrap();
        writer
            .write_bits_order(&BitVec::<u8, Msb0>::from_slice(&[0xab, 0xcd]), Order::Msb0)
            .unwrap();
        writer.finalize().unwrap();

        assert_eq_hex!(stale.into_inner(), fresh.into_inner());
        assert_eq!(pending, (true, Order::Msb0));
    }

    #[test]
    fn test_write_bits_uint_fields_matches_individual_fields() {
        let prefix = bitvec![u8, Msb0; 1, 0, 1];
        let fields = bitvec![u8, Msb0; 1, 0, 1, 1, 0, 0, 1];

        let mut grouped = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut grouped);
        writer.write_bits_order(&prefix, Order::Lsb0).unwrap();
        writer.write_bits_uint_fields(0b101_1001, &[3, 4]).unwrap();
        writer.finalize().unwrap();

        let mut individual = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut individual);
        writer.write_bits_order(&prefix, Order::Lsb0).unwrap();
        writer.write_bits_order(&fields[..3], Order::Msb0).unwrap();
        writer.write_bits_order(&fields[3..], Order::Msb0).unwrap();
        writer.finalize().unwrap();

        let grouped_output = grouped.into_inner();
        let individual_output = individual.into_inner();
        assert_eq!(grouped_output.as_slice(), &[0xb5, 0x40]);
        assert_eq!(grouped_output, individual_output);

        let mut writer = Writer::new(Cursor::new(vec![]));
        writer.write_bits_uint_fields(u64::MAX, &[64]).unwrap();
        writer.finalize().unwrap();
        assert_eq!(writer.inner.into_inner(), [0xff; 8]);
    }

    #[test]
    fn test_writer_bytes() {
        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);

        let input = hex!("aa");
        writer.write_bytes(&input).unwrap();

        assert_eq!(&mut out_buf.into_inner(), &mut vec![0xaa]);
    }

    #[test]
    fn test_bit_order() {
        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0], Order::Msb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1], Order::Msb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b1010_0101]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0], Order::Lsb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1], Order::Lsb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b0101_1010]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0], Order::Msb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1], Order::Lsb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b1010_0101]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0], Order::Msb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1, 0, 1], Order::Msb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b1010_1001, 0b0101_0000]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0], Order::Lsb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1, 0, 1], Order::Lsb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b0110_1010, 0b0000_0101]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0], Order::Lsb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1, 0, 1], Order::Msb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq_hex!(out_buf.into_inner(), [0b0110_1010, 0b0101_0000]);

        let mut out_buf = Cursor::new(vec![]);
        let mut writer = Writer::new(&mut out_buf);
        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 0, 1, 0, 1, 0], Order::Msb0)
            .unwrap();
        writer
            .write_bits_order(&bitvec![u8, Msb0; 0, 1, 0, 1, 0, 1], Order::Lsb0)
            .unwrap();
        writer.finalize().unwrap();
        assert_eq!(out_buf.into_inner(), [0b1010_1001, 0b0000_0101]);
    }

    #[cfg(all(feature = "alloc", feature = "bits"))]
    #[test]
    // Issue #678
    fn test_regression_stream_position() {
        let mut target = vec![];
        let mut writer = Writer::new(Cursor::new(&mut target));

        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 1, 1, 1], Order::Msb0)
            .unwrap();

        let pos = writer.stream_position().unwrap();
        assert_eq!(pos, 0);

        writer
            .write_bits_order(&bitvec![u8, Msb0; 1, 1, 1, 1], Order::Msb0)
            .unwrap();

        writer.finalize().unwrap();
        assert_eq!(target, [0xFF]);
    }
}

/// A writer into a byte slice, as [`Cursor`](no_std_io::io::Cursor) over a
/// slice is, whose writes of a length known at compile time copy with a
/// load and a store.
///
/// `Cursor::write_all` copies through `memcpy` for any length, which
/// `to_slice` of a struct of a few fields calls for each run of them.
#[derive(Debug)]
pub struct SliceWriter<'a> {
    bytes: &'a mut [u8],
    // Like Cursor, allow seeks beyond the addressable slice range.
    position: u64,
}

impl<'a> SliceWriter<'a> {
    /// A writer at the start of `bytes`.
    #[inline]
    pub fn new(bytes: &'a mut [u8]) -> Self {
        Self { bytes, position: 0 }
    }
}

impl no_std_io::io::Write for SliceWriter<'_> {
    #[inline(always)]
    fn write(&mut self, buf: &[u8]) -> no_std_io::io::Result<usize> {
        let start = self.position.min(self.bytes.len() as u64) as usize;
        let length = buf.len().min(self.bytes.len() - start);
        self.bytes[start..start + length].copy_from_slice(&buf[..length]);
        self.position += length as u64;
        Ok(length)
    }

    #[inline(always)]
    fn write_all(&mut self, buf: &[u8]) -> no_std_io::io::Result<()> {
        match usize::try_from(self.position)
            .ok()
            .and_then(|start| self.bytes.get_mut(start..))
            .and_then(|rest| rest.get_mut(..buf.len()))
        {
            Some(slot) => {
                slot.copy_from_slice(buf);
                self.position += buf.len() as u64;
                Ok(())
            }
            // As `Cursor` does, a write that does not fit fills what it can.
            None => self.write_all_cut(buf),
        }
    }

    #[inline]
    fn flush(&mut self) -> no_std_io::io::Result<()> {
        Ok(())
    }
}

impl SliceWriter<'_> {
    /// The rest of [`write_all`](no_std_io::io::Write::write_all) where `buf`
    /// does not fit: what fits is written, then the error `Cursor` gives.
    #[cold]
    fn write_all_cut(&mut self, buf: &[u8]) -> no_std_io::io::Result<()> {
        use no_std_io::io::Write;
        // An empty write succeeds even after seeking beyond the slice.
        if buf.is_empty() {
            return Ok(());
        }
        let written = self.write(buf)?;
        debug_assert!(written < buf.len());
        Err(no_std_io::io::ErrorKind::WriteZero.into())
    }
}

impl no_std_io::io::Seek for SliceWriter<'_> {
    fn seek(&mut self, position: no_std_io::io::SeekFrom) -> no_std_io::io::Result<u64> {
        use no_std_io::io::{ErrorKind, SeekFrom};
        self.position = match position {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(offset) => (self.bytes.len() as u64).checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        }
        .ok_or(ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

#[cfg(all(feature = "std", test))]
mod slice_writer_tests {
    use super::*;
    use no_std_io::io::{Cursor, Seek, SeekFrom, Write};

    /// Each step of writes and seeks leaves the bytes and the position a
    /// `Cursor` does, and gives what it gives.
    #[test]
    fn a_slice_writer_writes_and_seeks_as_a_cursor() {
        type Step = dyn Fn(&mut dyn WriteSeek) -> String;
        let steps: &[&Step] = &[
            &|w| format!("{:?}", w.write_all(&[1, 2, 3]).is_ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(-1)).ok()),
            &|w| format!("{:?}", w.write(&[9, 9]).ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::End(-2)).ok()),
            &|w| format!("{:?}", w.write_all(&[7, 7, 7]).is_ok()),
            &|w| format!("{:?}", w.stream_position().ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Start(20)).ok()),
            &|w| format!("{:?}", w.write(&[5]).ok()),
            &|w| format!("{:?}", w.stream_position().ok()),
            &|w| format!("{:?}", w.write_all(&[]).is_ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(-1)).ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(-30)).is_err()),
            &|w| format!("{:?}", w.seek(SeekFrom::Start(u64::MAX)).ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(1)).is_err()),
            &|w| format!("{:?}", w.stream_position().ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(i64::MIN)).ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(1)).ok()),
            &|w| format!("{:?}", w.seek(SeekFrom::Current(i64::MIN)).ok()),
        ];
        let (mut a, mut b) = ([0u8; 8], [0u8; 8]);
        {
            let mut cursor = Cursor::new(&mut a[..]);
            let mut slice = SliceWriter::new(&mut b);
            for (index, step) in steps.iter().enumerate() {
                assert_eq!(step(&mut slice), step(&mut cursor), "step {index}");
            }
        }
        assert_eq!(a, b);
    }

    trait WriteSeek: Write + Seek {}
    impl<T: Write + Seek> WriteSeek for T {}
}
