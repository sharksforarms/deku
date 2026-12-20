use core::convert::TryInto;

#[cfg(feature = "bits")]
use bitvec::prelude::*;
use no_std_io::io::{Read, Seek, Write};

use crate::ctx::*;
use crate::reader::{Reader, ReaderRet};
use crate::writer::Writer;
use crate::{DekuError, DekuReader, DekuWriter, deku_error};

/// "Read" trait: read bits and construct type
#[cfg(feature = "bits")]
trait DekuRead<'a, Ctx = ()> {
    /// Read bits and construct type
    /// * **input** - Input as bits
    /// * **ctx** - A context required by context-sensitive reading. A unit type `()` means no context
    ///   needed.
    ///
    /// Returns the amount of bits read after parsing in addition to Self.
    ///
    /// NOTE: since this is only used internally by primitive types, we don't need to verify the
    /// size of BitSize or ByteSize to check if they fit in the requested container size
    /// (size_of::<type>()).
    fn read(
        input: &'a crate::bitvec::BitSlice<u8, crate::bitvec::Msb0>,
        ctx: Ctx,
    ) -> Result<(usize, Self), DekuError>
    where
        Self: Sized;
}

// specialize u8 for ByteSize
#[cfg(feature = "bits")]
impl DekuRead<'_, (Endian, ByteSize)> for u8 {
    #[inline]
    fn read(
        input: &BitSlice<u8, Msb0>,
        (_, _): (Endian, ByteSize),
    ) -> Result<(usize, Self), DekuError> {
        const MAX_TYPE_BITS: usize = BitSize::of::<u8>().0;

        // PANIC: We already check that input.len() < bit_size above, so no panic will happen
        let value = input[..MAX_TYPE_BITS].load::<u8>();
        Ok((MAX_TYPE_BITS, value))
    }
}

impl DekuReader<'_, (Endian, ByteSize, Order)> for u8 {
    /// Ignore endian, as this is a `u8`
    #[inline(always)]
    fn from_reader_with_ctx<R: Read + Seek>(
        reader: &mut Reader<R>,
        (_endian, _size, order): (Endian, ByteSize, Order),
    ) -> Result<u8, DekuError> {
        const MAX_TYPE_BYTES: usize = core::mem::size_of::<u8>();
        let mut buf = [0; MAX_TYPE_BYTES];
        reader.read_bytes_const_into::<MAX_TYPE_BYTES>(&mut buf, order)?;
        Ok(<u8>::from_be_bytes(buf))
    }
}

#[cfg(feature = "bits")]
impl DekuWriter<(Endian, BitSize)> for u8 {
    /// Ignore endian, as this is a `u8`
    #[inline(always)]
    fn to_writer<W: Write + Seek>(
        &self,
        writer: &mut Writer<W>,
        (_, bit_size): (Endian, BitSize),
    ) -> Result<(), DekuError> {
        // endian doens't matter
        <u8>::to_writer(self, writer, (Endian::Big, bit_size, Order::default()))
    }
}

#[cfg(feature = "bits")]
impl DekuWriter<(Endian, BitSize, Order)> for u8 {
    /// Ignore endian, as this is a `u8`
    #[inline(always)]
    fn to_writer<W: Write + Seek>(
        &self,
        writer: &mut Writer<W>,
        (_, size, order): (Endian, BitSize, Order),
    ) -> Result<(), DekuError> {
        let bit_size: usize = size.0;
        const MAX_TYPE_BITS: usize = BitSize::of::<u8>().0;

        // Fast path, ahead of the bit-slice view: for a `u8` the checks below are
        // "does it fit" and "are there bits above `bit_size`", both of which are
        // integer comparisons. `first_one` over a bit-slice is not.
        if order == Order::Msb0 && writer.leftover.1 == Order::Msb0 && bit_size <= MAX_TYPE_BITS {
            if bit_size < MAX_TYPE_BITS && (*self >> bit_size) != 0 {
                return Err(deku_error!(
                    DekuError::InvalidParam,
                    "bit size of input is larger than bit requested size",
                    "{} exceeds {}",
                    MAX_TYPE_BITS - (self.leading_zeros() as usize),
                    bit_size
                ));
            }
            return writer.write_bits_uint_msb0(u64::from(*self), bit_size);
        }

        let input = self.to_le_bytes();

        let input_bits = input.view_bits::<Msb0>();

        if bit_size > input_bits.len() {
            return Err(deku_error!(
                DekuError::InvalidParam,
                "Bit size is larger than input",
                "{} exceeds {}",
                bit_size,
                input_bits.len()
            ));
        }

        // Check for extra bits before sending into writer
        if let Some(first) = input_bits.first_one() {
            let max = MAX_TYPE_BITS - bit_size;
            if max > first {
                return Err(deku_error!(
                    DekuError::InvalidParam,
                    "bit size of input is larger than bit requested size",
                    "{} exceeds {}",
                    MAX_TYPE_BITS - first,
                    bit_size
                ));
            }
        }
        writer.write_bits_order(&input_bits[input_bits.len() - bit_size..], order)?;
        Ok(())
    }
}

impl DekuWriter<(Endian, ByteSize, Order)> for u8 {
    /// Ignore endian and byte_size, as this is a `u8`
    #[inline(always)]
    fn to_writer<W: Write + Seek>(
        &self,
        writer: &mut Writer<W>,
        (_, _, _): (Endian, ByteSize, Order),
    ) -> Result<(), DekuError> {
        let input = self.to_le_bytes();
        writer.write_bytes(&input)?;
        Ok(())
    }
}

impl DekuWriter<(Endian, ByteSize)> for u8 {
    /// Ignore endian and byte_size, as this is a `u8`
    #[inline(always)]
    fn to_writer<W: Write + Seek>(
        &self,
        writer: &mut Writer<W>,
        (_, _): (Endian, ByteSize),
    ) -> Result<(), DekuError> {
        let input = self.to_le_bytes();
        writer.write_bytes(&input)?;
        Ok(())
    }
}

/// The value of a little-endian field in `Msb0` from `raw`, its `bits` bits as
/// [`Reader::read_bits_uint_msb0`] reads them, as `DekuRead::read` gives it.
///
/// `BitSlice::load_le` of the same bytes gives the same value, but it loops over
/// the bytes with a mask for each. With it, `deku_callgrind` `read_bits` took
/// 191 instructions, and with this function 36.
#[cfg(feature = "bits")]
#[inline(always)]
fn le_msb0_value(raw: u64, bits: usize) -> u64 {
    debug_assert!((1..=64).contains(&bits));
    // The field's bytes in the order they were read, the last one short of
    // 8 bits with its bits at the top.
    let mut bytes = (raw << (64 - bits)).to_be_bytes();
    // A little-endian field keeps the bits of that last byte at the bottom.
    let rest = bits % 8;
    if rest != 0 {
        bytes[bits / 8] >>= 8 - rest;
    }
    u64::from_le_bytes(bytes)
}

macro_rules! ImplDekuReadBits {
    ($typ:ty, $inner:ty) => {
        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, BitSize, Order)> for $typ {
            #[inline]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size, order): (Endian, BitSize, Order),
            ) -> Result<(usize, Self), DekuError> {
                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                let bit_size: usize = size.0;

                let input_is_le = endian.is_le();

                // PANIC: We already check that input.len() < bit_size above, so no panic will happen
                let bit_slice = &input;

                let pad = 8 * bit_slice.len().div_ceil(8) - bit_slice.len();
                debug_assert!(MAX_TYPE_BITS >= bit_slice.len() + pad);

                // if everything is aligned, just read the value
                if pad == 0 && bit_slice.len() == MAX_TYPE_BITS && order != Order::Lsb0 {
                    let bytes = bit_slice.domain().region().unwrap().1;

                    if bytes.len() * 8 == MAX_TYPE_BITS {
                        // Read value
                        let value = if input_is_le {
                            <$typ>::from_le_bytes(bytes.try_into()?)
                        } else {
                            <$typ>::from_be_bytes(bytes.try_into()?)
                        };
                        return Ok((bit_size, value));
                    }
                }

                // Fast path: big-endian, Msb0 bit order.
                //
                // The generic paths below zero-extend the value to the container
                // width by calling `BoundedBitVec::insert(0, false)` once per
                // padding bit, and each `insert` shifts the entire backing array
                // right by one bit. That is O(MAX_TYPE_BITS) bit operations per
                // padding bit, i.e. O(MAX_TYPE_BITS * (MAX_TYPE_BITS - bit_size))
                // per field -- for a 1-bit field in a u64 that is 63 whole-array
                // shifts. `load_be` performs the identical zero-extension in one
                // step. Only Msb0 + big-endian is handled here; the Lsb0 and
                // little-endian paths keep their existing behaviour.
                if !input_is_le && order == Order::Msb0 && bit_size > 0 {
                    let value = bit_slice.load_be::<$inner>();
                    return Ok((bit_size, <$typ>::from_be_bytes(value.to_be_bytes())));
                }

                // if read from Lsb order and it's especially cursed since its not just within one byte...
                // read_bits returned: [0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 1]
                //                     | second     |    first            |
                // we want to read from right to left when lsb (without using BitVec BitFields)
                //
                // Turning this into [0x23, 0x01] (then appending till type size)
                debug_assert_eq!(bit_size, bit_slice.len());
                const MAX_TYPE_BYTES: usize = core::mem::size_of::<$typ>();
                if order == Order::Lsb0 {
                    let mut bits = crate::BoundedBitVec::<[u8; MAX_TYPE_BYTES], Msb0>::new();

                    bits.extend_from_bitslice(&bit_slice);

                    for _ in 0..pad {
                        bits.insert(0, false);
                    }

                    let mut buf = [0u8; MAX_TYPE_BYTES];
                    let skip = if input_is_le {
                        0
                    } else {
                        MAX_TYPE_BYTES - bit_slice.len().div_ceil(8)
                    };

                    for (slice, slot) in bits
                        .as_bitslice()
                        .rchunks_exact(8)
                        .zip(buf.iter_mut().skip(skip))
                    {
                        *slot = slice.load_be();
                    }

                    // Read value
                    let value = if input_is_le {
                        <$typ>::from_le_bytes(buf.try_into().unwrap())
                    } else {
                        <$typ>::from_be_bytes(buf.try_into().unwrap())
                    };

                    Ok((bit_size, value))
                } else {
                    // Create a new BoundedBitVec from the slice and pad un-aligned chunks
                    // i.e. [10010110, 1110] -> [10010110, 00001110]
                    let bits: crate::BoundedBitVec<[u8; MAX_TYPE_BYTES], Msb0> = {
                        let mut bits = crate::BoundedBitVec::new();

                        // Copy bits to new BoundedBitVec
                        bits.extend_from_bitslice(&bit_slice);

                        // Some padding to next byte
                        let index = if input_is_le {
                            bits.len() - (8 - pad)
                        } else {
                            0
                        };
                        for _ in 0..pad {
                            bits.insert(index, false);
                        }

                        // Pad up-to size of type
                        for _ in 0..(MAX_TYPE_BITS - bits.len()) {
                            if input_is_le {
                                bits.push(false);
                            } else {
                                bits.insert(0, false);
                            }
                        }

                        bits
                    };
                    let bytes = bits.as_raw_slice();

                    // Read value
                    let value = if input_is_le {
                        <$typ>::from_le_bytes(bytes.try_into()?)
                    } else {
                        <$typ>::from_be_bytes(bytes.try_into()?)
                    };

                    Ok((bit_size, value))
                }
            }
        }

        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, BitSize)> for $typ {
            #[inline(never)]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size): (Endian, BitSize),
            ) -> Result<(usize, Self), DekuError> {
                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                let bit_size: usize = size.0;

                let input_is_le = endian.is_le();

                let bit_slice = &input[..bit_size];

                let pad = 8 * bit_slice.len().div_ceil(8) - bit_slice.len();

                // if everything is aligned, just read the value
                if pad == 0 && bit_slice.len() == MAX_TYPE_BITS {
                    let bytes = bit_slice.domain().region().unwrap().1;

                    if bytes.len() * 8 == MAX_TYPE_BITS {
                        // Read value
                        let value = if input_is_le {
                            <$typ>::from_le_bytes(bytes.try_into()?)
                        } else {
                            <$typ>::from_be_bytes(bytes.try_into()?)
                        };
                        return Ok((bit_size, value));
                    }
                }

                // Fast path: big-endian. This impl has no `Order` parameter and
                // so is always Msb0. See the comment on the same fast path in
                // the `(Endian, BitSize, Order)` impl above for why the generic
                // path below is quadratic in the container width.
                if !input_is_le && bit_size > 0 {
                    let value = bit_slice.load_be::<$inner>();
                    return Ok((bit_size, <$typ>::from_be_bytes(value.to_be_bytes())));
                }

                // Create a new BoundedBitVec from the slice and pad un-aligned chunks
                // i.e. [10010110, 1110] -> [10010110, 00001110]
                const MAX_TYPE_BYTES: usize = core::mem::size_of::<$typ>();
                let bits: crate::BoundedBitVec<[u8; MAX_TYPE_BYTES], Msb0> = {
                    let mut bits = crate::BoundedBitVec::new();

                    // Copy bits to new BoundedBitVec
                    bits.extend_from_bitslice(&bit_slice);

                    // Some padding to next byte
                    let index = if input_is_le {
                        bits.len() - (8 - pad)
                    } else {
                        0
                    };
                    for _ in 0..pad {
                        bits.insert(index, false);
                    }

                    // Pad up-to size of type
                    for _ in 0..(MAX_TYPE_BITS - bits.len()) {
                        if input_is_le {
                            bits.push(false);
                        } else {
                            bits.insert(0, false);
                        }
                    }

                    bits
                };

                let bytes = bits.as_raw_slice();

                // Read value
                let value = if input_is_le {
                    <$typ>::from_le_bytes(bytes.try_into()?)
                } else {
                    <$typ>::from_be_bytes(bytes.try_into()?)
                };
                Ok((bit_size, value))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuReader<'_, (Endian, BitSize)> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size): (Endian, BitSize),
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                if size.0 > MAX_TYPE_BITS {
                    return Err(deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} bits cannot hold {} bits",
                        MAX_TYPE_BITS,
                        size.0
                    ));
                }
                // Fast path: big-endian, and `Order::default()` is Msb0. Reads the
                // field straight into an integer, with no `BitSlice` in between.
                if !endian.is_le() && size.0 > 0 && size.0 <= 64 {
                    let value = reader.read_bits_uint_msb0(size.0)? as $inner;
                    return Ok(<$typ>::from_be_bytes(value.to_be_bytes()));
                }
                // The same for little-endian.
                if endian.is_le() && size.0 > 0 && size.0 <= 64 {
                    let raw = reader.read_bits_uint_msb0_for_le(size.0)?;
                    let value = le_msb0_value(raw, size.0) as $inner;
                    return Ok(<$typ>::from_le_bytes(value.to_le_bytes()));
                }
                let mut bits = ::bitvec::array::BitArray::<[u8; { MAX_TYPE_BITS / 8 }], Msb0>::new(
                    [0; { MAX_TYPE_BITS / 8 }],
                );
                reader.read_bits_into(&mut bits[..size.0], Order::default())?;
                let a = <$typ>::read(&bits[..size.0], (endian, size))?;
                Ok(a.1)
            }
        }

        #[cfg(feature = "bits")]
        impl DekuReader<'_, (Endian, BitSize, Order)> for $typ {
            #[inline]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size, order): (Endian, BitSize, Order),
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                if size.0 > MAX_TYPE_BITS {
                    return Err(deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} cannot hold {} bits",
                        MAX_TYPE_BITS,
                        size.0
                    ));
                }
                // Fast path: big-endian, Msb0. See the `(Endian, BitSize)` impl above.
                if !endian.is_le() && order == Order::Msb0 && size.0 > 0 && size.0 <= 64 {
                    let value = reader.read_bits_uint_msb0(size.0)? as $inner;
                    return Ok(<$typ>::from_be_bytes(value.to_be_bytes()));
                }
                // The same for little-endian.
                if endian.is_le() && order == Order::Msb0 && size.0 > 0 && size.0 <= 64 {
                    let raw = reader.read_bits_uint_msb0_for_le(size.0)?;
                    let value = le_msb0_value(raw, size.0) as $inner;
                    return Ok(<$typ>::from_le_bytes(value.to_le_bytes()));
                }
                let mut bits = ::bitvec::array::BitArray::<[u8; { MAX_TYPE_BITS / 8 }], Msb0>::new(
                    [0; { MAX_TYPE_BITS / 8 }],
                );
                reader.read_bits_into(&mut bits[..size.0], order)?;
                let a = <$typ>::read(&bits[..size.0], (endian, size, order))?;
                Ok(a.1)
            }
        }
    };
}

macro_rules! ImplDekuReadBytes {
    ($typ:ty, $inner:ty) => {
        /// Ignore order
        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, ByteSize, Order)> for $typ {
            #[inline]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size, order): (Endian, ByteSize, Order),
            ) -> Result<(usize, Self), DekuError> {
                <$typ as DekuRead<'_, (Endian, BitSize, Order)>>::read(
                    input,
                    (endian, BitSize(size.0 * 8), order),
                )
            }
        }

        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, ByteSize)> for $typ {
            #[inline(never)]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size): (Endian, ByteSize),
            ) -> Result<(usize, Self), DekuError> {
                let bit_size = BitSize(size.0 * 8);

                <$typ>::read(input, (endian, bit_size))
            }
        }

        impl DekuReader<'_, (Endian, ByteSize, Order)> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size, order): (Endian, ByteSize, Order),
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BYTES: usize = core::mem::size_of::<$typ>();
                if size.0 > MAX_TYPE_BYTES {
                    return Err(deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} bytes cannot hold {} bytes",
                        MAX_TYPE_BYTES,
                        size.0
                    ));
                }
                let mut buf = [0; MAX_TYPE_BYTES];
                let ret = reader.read_bytes(size.0, &mut buf, order)?;
                let a = match ret {
                    ReaderRet::Bytes => {
                        if endian.is_le() {
                            <$typ>::from_le_bytes(buf.try_into().unwrap())
                        } else {
                            if size.0 != core::mem::size_of::<$typ>() {
                                let padding = core::mem::size_of::<$typ>() - size.0;
                                buf.copy_within(0..size.0, padding);
                                buf[..padding].fill(0x00);
                            }
                            <$typ>::from_be_bytes(buf.try_into().unwrap())
                        }
                    }
                    #[cfg(all(feature = "bits", feature = "alloc"))]
                    ReaderRet::Bits(Some(bits)) => {
                        let a = <$typ>::read(&bits, (endian, size, order))?;
                        a.1
                    }
                    #[cfg(all(feature = "bits", feature = "alloc"))]
                    ReaderRet::Bits(None) => {
                        return Err(deku_error!(DekuError::Parse, "no bits read from reader"));
                    }
                };
                Ok(a)
            }
        }
    };
}

macro_rules! ImplDekuReadSignExtend {
    ($typ:ty, $inner:ty) => {
        // Ignore Order, send back
        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, ByteSize, Order)> for $typ {
            #[inline]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size, order): (Endian, ByteSize, Order),
            ) -> Result<(usize, Self), DekuError> {
                <$typ as DekuRead<'_, (Endian, BitSize, Order)>>::read(
                    input,
                    (endian, BitSize(size.0 * 8), order),
                )
            }
        }

        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, BitSize, Order)> for $typ {
            #[inline]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size, order): (Endian, BitSize, Order),
            ) -> Result<(usize, Self), DekuError> {
                let (amt_read, value) = <$inner as DekuRead<'_, (Endian, BitSize, Order)>>::read(
                    input,
                    (endian, size, order),
                )?;

                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                let bit_size = size.0;
                let shift = MAX_TYPE_BITS - bit_size;
                let value = (value as $typ) << shift >> shift;
                Ok((amt_read, value))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, ByteSize)> for $typ {
            #[inline(never)]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size): (Endian, ByteSize),
            ) -> Result<(usize, Self), DekuError> {
                let (amt_read, value) =
                    <$inner as DekuRead<'_, (Endian, ByteSize)>>::read(input, (endian, size))?;

                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                let bit_size = size.0 * 8;
                let shift = MAX_TYPE_BITS - bit_size;
                let value = (value as $typ) << shift >> shift;
                Ok((amt_read, value))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuRead<'_, (Endian, BitSize)> for $typ {
            #[inline(never)]
            fn read(
                input: &BitSlice<u8, Msb0>,
                (endian, size): (Endian, BitSize),
            ) -> Result<(usize, Self), DekuError> {
                let (amt_read, value) =
                    <$inner as DekuRead<'_, (Endian, BitSize)>>::read(input, (endian, size))?;

                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                let bit_size = size.0;
                let shift = MAX_TYPE_BITS - bit_size;
                let value = (value as $typ) << shift >> shift;
                Ok((amt_read, value))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuReader<'_, (Endian, BitSize)> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size): (Endian, BitSize),
            ) -> Result<$typ, DekuError> {
                <$typ>::from_reader_with_ctx(reader, (endian, size, Order::default()))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuReader<'_, (Endian, BitSize, Order)> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size, order): (Endian, BitSize, Order),
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                if size.0 > MAX_TYPE_BITS {
                    return Err(deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} bits cannot hold {} bits",
                        MAX_TYPE_BITS,
                        size.0
                    ));
                }
                let mut bits = ::bitvec::array::BitArray::<[u8; { MAX_TYPE_BITS / 8 }], Msb0>::new(
                    [0; { MAX_TYPE_BITS / 8 }],
                );

                reader.read_bits_into(&mut bits[..size.0], order)?;
                let a = <$typ>::read(&bits[..size.0], (endian, size, order))?;
                Ok(a.1)
            }
        }

        impl DekuReader<'_, (Endian, ByteSize, Order)> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, size, order): (Endian, ByteSize, Order),
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BYTES: usize = core::mem::size_of::<$typ>();
                if size.0 > MAX_TYPE_BYTES {
                    return Err(deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} bytes cannot hold {} bytes",
                        MAX_TYPE_BYTES,
                        size.0
                    ));
                }
                let mut buf = [0; MAX_TYPE_BYTES];
                let ret = reader.read_bytes(size.0, &mut buf, order)?;
                let a = match ret {
                    ReaderRet::Bytes => {
                        let value = if endian.is_le() {
                            <$typ>::from_le_bytes(buf.try_into().unwrap())
                        } else {
                            if size.0 != core::mem::size_of::<$typ>() {
                                let padding = core::mem::size_of::<$typ>() - size.0;
                                buf.copy_within(0..size.0, padding);
                                buf[..padding].fill(0x00);
                            }
                            <$typ>::from_be_bytes(buf.try_into().unwrap())
                        };
                        // Sign-extend: a sub-width signed read zero-pads above, so the
                        // sign bit of the N-byte value must be propagated to the full type.
                        // A zero-byte read has no sign bit to propagate, and shifting by
                        // the full type width would overflow, so it is left as-is.
                        const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                        if size.0 == 0 {
                            value
                        } else {
                            let shift = MAX_TYPE_BITS - (size.0 * 8);
                            (value << shift) >> shift
                        }
                    }
                    #[cfg(all(feature = "bits", feature = "alloc"))]
                    ReaderRet::Bits(Some(bits)) => {
                        let a = <$typ>::read(&bits, (endian, size, order))?;
                        a.1
                    }
                    #[cfg(all(feature = "bits", feature = "alloc"))]
                    ReaderRet::Bits(None) => {
                        return Err(deku_error!(DekuError::Parse, "no bits read from reader"));
                    }
                };
                Ok(a)
            }
        }
    };
}

macro_rules! ForwardDekuRead {
    ($typ:ty) => {
        impl DekuReader<'_, (Endian, Order)> for $typ {
            #[inline]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, order): (Endian, Order),
            ) -> Result<$typ, DekuError> {
                let byte_size = core::mem::size_of::<$typ>();

                <$typ>::from_reader_with_ctx(reader, (endian, ByteSize(byte_size), order))
            }
        }

        impl DekuReader<'_, (Endian, ByteSize)> for $typ {
            #[inline]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (endian, byte_size): (Endian, ByteSize),
            ) -> Result<$typ, DekuError> {
                <$typ>::from_reader_with_ctx(reader, (endian, byte_size, Order::default()))
            }
        }

        // Only have `endian`, specialize and use read_bytes_const
        impl DekuReader<'_, Endian> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                endian: Endian,
            ) -> Result<$typ, DekuError> {
                const MAX_TYPE_BYTES: usize = core::mem::size_of::<$typ>();
                let mut buf = [0; MAX_TYPE_BYTES];
                reader.read_bytes_const_into::<MAX_TYPE_BYTES>(&mut buf, Order::default())?;
                if endian.is_le() {
                    Ok(<$typ>::from_le_bytes(buf))
                } else {
                    Ok(<$typ>::from_be_bytes(buf))
                }
            }
        }

        // Only have `byte_size`, set `endian` to `Endian::default`.
        impl DekuReader<'_, ByteSize> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                byte_size: ByteSize,
            ) -> Result<$typ, DekuError> {
                let endian = Endian::default();

                let a = <$typ>::from_reader_with_ctx(reader, (endian, byte_size))?;
                Ok(a)
            }
        }

        //// Only have `bit_size`, set `endian` to `Endian::default`.
        #[cfg(feature = "bits")]
        impl DekuReader<'_, BitSize> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                bit_size: BitSize,
            ) -> Result<$typ, DekuError> {
                let endian = Endian::default();

                if (bit_size.0 % 8) == 0 {
                    <$typ>::from_reader_with_ctx(reader, (endian, ByteSize(bit_size.0 / 8)))
                } else {
                    <$typ>::from_reader_with_ctx(reader, (endian, bit_size))
                }
            }
        }

        //// Only have `bit_size`, set `endian` to `Endian::default`.
        #[cfg(feature = "bits")]
        impl DekuReader<'_, (BitSize, Order)> for $typ {
            #[inline]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                (bit_size, order): (BitSize, Order),
            ) -> Result<$typ, DekuError> {
                let endian = Endian::default();

                if (bit_size.0 % 8) == 0 {
                    <$typ>::from_reader_with_ctx(reader, (endian, ByteSize(bit_size.0 / 8), order))
                } else {
                    <$typ>::from_reader_with_ctx(reader, (endian, bit_size, order))
                }
            }
        }

        impl DekuReader<'_, Order> for $typ {
            #[inline]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                order: Order,
            ) -> Result<$typ, DekuError> {
                <$typ>::from_reader_with_ctx(reader, (Endian::default(), order))
            }
        }

        impl DekuReader<'_> for $typ {
            #[inline(always)]
            fn from_reader_with_ctx<R: Read + Seek>(
                reader: &mut Reader<R>,
                _: (),
            ) -> Result<$typ, DekuError> {
                <$typ>::from_reader_with_ctx(reader, Endian::default())
            }
        }
    };
}

/// Whether the write impls of a type treat it as signed.
#[cfg(feature = "bits")]
macro_rules! IsSigned {
    (Signed) => {
        true
    };
    (Unsigned) => {
        false
    };
}

/// Returns an error where a signed value needs more than `bit_size` bits,
/// with its sign bit.
#[cfg(feature = "bits")]
macro_rules! CheckSignedFits {
    (Unsigned, $value:expr, $bit_size:expr) => {};
    (Signed, $value:expr, $bit_size:expr) => {
        let value = *$value;
        let unused = if value < 0 {
            value.leading_ones()
        } else {
            value.leading_zeros()
        } as usize;
        let needed = match value {
            0 => 0,
            _ => core::mem::size_of_val(&value) * 8 - unused + 1,
        };
        if needed > $bit_size {
            return Err(deku_error!(
                DekuError::InvalidParam,
                "bit size of input is larger than requested size",
                "{} exceeds {}",
                needed,
                $bit_size
            ));
        }
    };
}

macro_rules! ImplDekuWrite {
    ($typ:ty, $signed_type:ident) => {
        #[cfg(feature = "bits")]
        impl DekuWriter<(Endian, BitSize, Order)> for $typ {
            #[inline]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, size, order): (Endian, BitSize, Order),
            ) -> Result<(), DekuError> {
                let input = match endian {
                    Endian::Little => self.to_le_bytes(),
                    Endian::Big => self.to_be_bytes(),
                };

                let bit_size: usize = size.0;

                let input_bits = input.view_bits::<Msb0>();

                if bit_size > input_bits.len() {
                    return Err(deku_error!(
                        DekuError::InvalidParam,
                        "bit size is larger than input",
                        "{} exceeds {}",
                        bit_size,
                        input_bits.len()
                    ));
                }

                CheckSignedFits!($signed_type, self, bit_size);

                match (endian, order) {
                    (Endian::Little, Order::Lsb0) | (Endian::Little, Order::Msb0) => {
                        let input_bits_lsb = input.view_bits::<Lsb0>();
                        if let Some(last) = input_bits_lsb
                            .last_one()
                            .filter(|_| !IsSigned!($signed_type))
                        {
                            let last = last + 1;
                            let max = bit_size;
                            if last > max {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than requested size",
                                    "{} exceeds {}",
                                    last,
                                    bit_size
                                ));
                            }
                        }

                        let mut remaining_bits = bit_size;
                        for chunk in input_bits.chunks(8) {
                            if chunk.len() > remaining_bits {
                                writer.write_bits_order(
                                    &chunk[chunk.len() - remaining_bits..],
                                    order,
                                )?;
                                break;
                            } else {
                                writer.write_bits_order(&chunk, order)?;
                            }
                            remaining_bits -= chunk.len();
                        }
                    }
                    (Endian::Big, Order::Lsb0) => {
                        const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                        if let Some(first) =
                            input_bits.first_one().filter(|_| !IsSigned!($signed_type))
                        {
                            let max = MAX_TYPE_BITS - bit_size;
                            if max > first {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than requested size",
                                    "{} exceeds {}",
                                    MAX_TYPE_BITS - first,
                                    bit_size
                                ));
                            }
                        }

                        if bit_size <= 8 {
                            writer.write_bits_order(
                                &input_bits[input_bits.len() - bit_size..],
                                order,
                            )?;
                        } else {
                            let mut remaining_bits = bit_size;
                            for chunk in input_bits.chunks(8) {
                                if chunk.len() > remaining_bits {
                                    writer.write_bits_order(
                                        &chunk[chunk.len() - remaining_bits..],
                                        order,
                                    )?;
                                    break;
                                } else {
                                    writer.write_bits_order(&chunk, order)?;
                                }
                                remaining_bits -= chunk.len();
                            }
                        }
                    }
                    (Endian::Big, Order::Msb0) => {
                        const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;

                        // Fast path, ahead of the bit-slice scan. Significant-bit
                        // count from the big-endian bytes is the same test as
                        // `first_one`: that check errors when
                        // `MAX_TYPE_BITS - bit_size > first`, i.e. when
                        // `MAX_TYPE_BITS - first` (the significant bits) exceeds
                        // `bit_size`.
                        if bit_size <= 64 && writer.leftover.1 == Order::Msb0 {
                            let significant = match input.iter().position(|b| *b != 0) {
                                Some(i) => {
                                    (input.len() - i) * 8 - (input[i].leading_zeros() as usize)
                                }
                                None => 0,
                            };
                            if !IsSigned!($signed_type) && significant > bit_size {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than requested size",
                                    "{} exceeds {}",
                                    significant,
                                    bit_size
                                ));
                            }
                            // The value fits in `bit_size <= 64` bits, so the low
                            // eight bytes carry all of it even for a 128-bit
                            // container.
                            let mut value: u64 = 0;
                            for &byte in &input[input.len().saturating_sub(8)..] {
                                value = (value << 8) | u64::from(byte);
                            }
                            return writer.write_bits_uint_msb0(value, bit_size);
                        }

                        if let Some(first) =
                            input_bits.first_one().filter(|_| !IsSigned!($signed_type))
                        {
                            let max = MAX_TYPE_BITS - bit_size;
                            if max > first {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than requested size",
                                    "{} exceeds {}",
                                    MAX_TYPE_BITS - first,
                                    bit_size
                                ));
                            }
                        }

                        // big endian
                        // Example read 10 bits u32 [0xAB, 0b11_000000]
                        // => [00000000, 00000000, 00000010, 10101111]
                        writer.write_bits_order(
                            &input_bits[input_bits.len() - bit_size..],
                            Order::Msb0,
                        )?;
                    }
                }

                Ok(())
            }
        }

        ImplDekuWriteDetails!($typ, $signed_type);

        impl DekuWriter<(Endian, ByteSize)> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, size): (Endian, ByteSize),
            ) -> Result<(), DekuError> {
                let input = match endian {
                    Endian::Little => self.to_le_bytes(),
                    Endian::Big => self.to_be_bytes(),
                };

                const TYPE_SIZE: usize = core::mem::size_of::<$typ>();
                if size.0 > TYPE_SIZE {
                    return Err(deku_error!(
                        DekuError::InvalidParam,
                        "byte size is larger than input",
                        "{} exceeds {}",
                        size.0,
                        TYPE_SIZE
                    ));
                }

                let input = if matches!(endian, Endian::Big) {
                    &input[TYPE_SIZE - size.0 as usize..]
                } else {
                    &input[..size.0 as usize]
                };

                writer.write_bytes(&input)?;
                Ok(())
            }
        }

        /// When using Endian and ByteSize, Order is not used
        impl DekuWriter<(Endian, ByteSize, Order)> for $typ {
            #[inline]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, size, _order): (Endian, ByteSize, Order),
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, (endian, size))
            }
        }
    };
}

macro_rules! ImplDekuWriteDetails {
    ($typ:ty, Unsigned) => {
        #[cfg(feature = "bits")]
        impl DekuWriter<(Endian, BitSize)> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, size): (Endian, BitSize),
            ) -> Result<(), DekuError> {
                let input = match endian {
                    Endian::Little => self.to_le_bytes(),
                    Endian::Big => self.to_be_bytes(),
                };

                let bit_size: usize = size.0;

                let input_bits = input.view_bits::<Msb0>();

                if bit_size > input_bits.len() {
                    return Err(deku_error!(
                        DekuError::InvalidParam,
                        "bit size is larger than input",
                        "{} exceeds {}",
                        bit_size,
                        input_bits.len()
                    ));
                }

                if matches!(endian, Endian::Little) {
                    // Check if this is a value that will fit inside the required bits, if
                    // not, throw an error
                    let input_bits_lsb = input.view_bits::<Lsb0>();
                    if let Some(last) = input_bits_lsb.last_one() {
                        let last = last + 1;
                        let max = bit_size;
                        if last > max {
                            return Err(deku_error!(
                                DekuError::InvalidParam,
                                "bit size of input is larger than requested size",
                                "{} exceeds {}",
                                last,
                                bit_size
                            ));
                        }
                    }

                    // Example read 10 bits u32 [0xAB, 0b11_000000]
                    // => [10101011, 00000011, 00000000, 00000000]
                    let mut remaining_bits = bit_size;
                    for chunk in input_bits.chunks(8) {
                        if chunk.len() > remaining_bits {
                            writer.write_bits(&chunk[chunk.len() - remaining_bits..])?;
                            break;
                        } else {
                            writer.write_bits(&chunk)?;
                        }
                        remaining_bits -= chunk.len();
                    }
                } else {
                    const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                    // Check for extra bits before sending into writer
                    if let Some(first) = input_bits.first_one() {
                        let max = (MAX_TYPE_BITS - bit_size);
                        if max > first {
                            return Err(deku_error!(
                                DekuError::InvalidParam,
                                "bit size of input is larger than bit requested size",
                                "{} exceeds {}",
                                MAX_TYPE_BITS - first,
                                bit_size
                            ));
                        }
                    }
                    // Example read 10 bits u32 [0xAB, 0b11_000000]
                    // => [00000000, 00000000, 00000010, 10101111]
                    writer.write_bits(&input_bits[input_bits.len() - bit_size..])?;
                }
                Ok(())
            }
        }
    };
    ($typ:ty, Signed) => {
        #[cfg(feature = "bits")]
        impl DekuWriter<(Endian, BitSize)> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, size): (Endian, BitSize),
            ) -> Result<(), DekuError> {
                let input = match endian {
                    Endian::Little => self.to_le_bytes(),
                    Endian::Big => self.to_be_bytes(),
                };

                let bit_size: usize = size.0;

                let input_bits = input.view_bits::<Msb0>();

                if bit_size > input_bits.len() {
                    return Err(deku_error!(
                        DekuError::InvalidParam,
                        "bit size is larger than input",
                        "{} exceeds {}",
                        bit_size,
                        input_bits.len()
                    ));
                }

                if matches!(endian, Endian::Little) {
                    // Check if this is a value that will fit inside the required bits, if
                    // not, throw an error
                    if *self >= 0 {
                        let input_bits_lsb = input.view_bits::<Lsb0>();
                        if let Some(last) = input_bits_lsb.last_one() {
                            let last = last + 2;
                            let max = bit_size;
                            if last > max {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than bit requested size",
                                    "{} exceeds {}",
                                    last,
                                    bit_size
                                ));
                            }
                        }
                    } else {
                        let input_bits_lsb = input.view_bits::<Lsb0>();
                        if let Some(last) = input_bits_lsb.last_zero() {
                            let last = last + 2;
                            let max = bit_size;
                            if last > max {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than requested bit size",
                                    "{} exceeds {}",
                                    last,
                                    bit_size
                                ));
                            }
                        }
                    }

                    // Example read 10 bits u32 [0xAB, 0b11_000000]
                    // => [10101011, 00000011, 00000000, 00000000]
                    let mut remaining_bits = bit_size;
                    for chunk in input_bits.chunks(8) {
                        if chunk.len() > remaining_bits {
                            writer.write_bits(&chunk[chunk.len() - remaining_bits..])?;
                            break;
                        } else {
                            writer.write_bits(&chunk)?;
                        }
                        remaining_bits -= chunk.len();
                    }
                } else {
                    const MAX_TYPE_BITS: usize = BitSize::of::<$typ>().0;
                    // Check for extra bits before sending into writer
                    if *self >= 0 {
                        if let Some(first) = input_bits.first_one() {
                            let max = (MAX_TYPE_BITS - bit_size);
                            if max + 1 > first {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than bit requested size",
                                    "{} exceeds {}",
                                    MAX_TYPE_BITS - first,
                                    bit_size
                                ));
                            }
                        }
                    } else {
                        if let Some(first) = input_bits.first_zero() {
                            let max = (MAX_TYPE_BITS - bit_size);
                            if max + 1 > first {
                                return Err(deku_error!(
                                    DekuError::InvalidParam,
                                    "bit size of input is larger than bit requested size",
                                    "{} exceeds {}",
                                    MAX_TYPE_BITS - first,
                                    bit_size
                                ));
                            }
                        }
                    }
                    // Example read 10 bits u32 [0xAB, 0b11_000000]
                    // => [00000000, 00000000, 00000010, 10101111]
                    writer.write_bits(&input_bits[input_bits.len() - bit_size..])?;
                }
                Ok(())
            }
        }
    };
}

macro_rules! ImplDekuWriteOnlyEndian {
    ($typ:ty) => {
        impl DekuWriter<Endian> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                endian: Endian,
            ) -> Result<(), DekuError> {
                let input = match endian {
                    Endian::Little => self.to_le_bytes(),
                    Endian::Big => self.to_be_bytes(),
                };
                writer.write_bytes(&input)?;
                Ok(())
            }
        }
    };
}

macro_rules! ForwardDekuWrite {
    ($typ:ty) => {
        #[cfg(feature = "bits")]
        impl DekuWriter<(BitSize, Order)> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (bit_size, order): (BitSize, Order),
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, (Endian::default(), bit_size, order))
            }
        }

        impl DekuWriter<(Endian, Order)> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                (endian, order): (Endian, Order),
            ) -> Result<(), DekuError> {
                let byte_size = core::mem::size_of::<$typ>();
                <$typ>::to_writer(self, writer, (endian, ByteSize(byte_size), order))
            }
        }

        #[cfg(feature = "bits")]
        impl DekuWriter<BitSize> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                bit_size: BitSize,
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, (Endian::default(), bit_size))
            }
        }

        impl DekuWriter<ByteSize> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                byte_size: ByteSize,
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, (Endian::default(), byte_size))
            }
        }

        impl DekuWriter<Order> for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                order: Order,
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, (Endian::default(), order))
            }
        }

        impl DekuWriter for $typ {
            #[inline(always)]
            fn to_writer<W: Write + Seek>(
                &self,
                writer: &mut Writer<W>,
                _: (),
            ) -> Result<(), DekuError> {
                <$typ>::to_writer(self, writer, Endian::default())
            }
        }
    };
}
macro_rules! ImplDekuTraitsBytesUnsigned {
    ($typ:ty) => {
        ImplDekuReadBytes!($typ, $typ);
        ImplDekuWrite!($typ, Unsigned);
    };
    ($typ:ty, $inner:ty) => {
        ImplDekuReadBytes!($typ, $inner);
    };
}

macro_rules! ImplDekuTraitsUnsigned {
    ($typ:ty) => {
        ImplDekuReadBits!($typ, $typ);
        ForwardDekuRead!($typ);

        ImplDekuWriteOnlyEndian!($typ);
        ForwardDekuWrite!($typ);
    };
    ($typ:ty, $inner:ty) => {
        ImplDekuReadBits!($typ, $inner);
        ForwardDekuRead!($typ);

        ImplDekuWrite!($typ, Unsigned);
        ImplDekuWriteOnlyEndian!($typ);
        ForwardDekuWrite!($typ);
    };
}

macro_rules! ImplDekuTraitsSigned {
    ($typ:ty, $inner:ty) => {
        ImplDekuReadSignExtend!($typ, $inner);
        ForwardDekuRead!($typ);

        ImplDekuWrite!($typ, Signed);
        ImplDekuWriteOnlyEndian!($typ);
        ForwardDekuWrite!($typ);
    };
}

ImplDekuTraitsUnsigned!(u8);
ImplDekuTraitsUnsigned!(u16);
ImplDekuTraitsBytesUnsigned!(u16);
ImplDekuTraitsUnsigned!(u32);
ImplDekuTraitsBytesUnsigned!(u32);
ImplDekuTraitsUnsigned!(u64);
ImplDekuTraitsBytesUnsigned!(u64);
ImplDekuTraitsUnsigned!(u128);
ImplDekuTraitsBytesUnsigned!(u128);
ImplDekuTraitsUnsigned!(usize);
ImplDekuTraitsBytesUnsigned!(usize);

ImplDekuTraitsSigned!(i8, u8);
ImplDekuTraitsSigned!(i16, u16);
ImplDekuTraitsSigned!(i32, u32);
ImplDekuTraitsSigned!(i64, u64);
ImplDekuTraitsSigned!(i128, u128);
ImplDekuTraitsSigned!(isize, usize);

ImplDekuTraitsUnsigned!(f32, u32);
ImplDekuTraitsBytesUnsigned!(f32, u32);
ImplDekuTraitsUnsigned!(f64, u64);
ImplDekuTraitsBytesUnsigned!(f64, u64);

use crate::DekuSize;

macro_rules! ImplDekuSize {
    ($typ:ty) => {
        impl DekuSize for $typ {
            const SIZE_BITS: usize = core::mem::size_of::<$typ>() * 8;
        }
    };
}

ImplDekuSize!(u8);
ImplDekuSize!(u16);
ImplDekuSize!(u32);
ImplDekuSize!(u64);
ImplDekuSize!(u128);
ImplDekuSize!(usize);

ImplDekuSize!(i8);
ImplDekuSize!(i16);
ImplDekuSize!(i32);
ImplDekuSize!(i64);
ImplDekuSize!(i128);
ImplDekuSize!(isize);

ImplDekuSize!(f32);
ImplDekuSize!(f64);

#[cfg(feature = "std")]
#[cfg(test)]
mod tests {
    #[cfg(any(feature = "bits", feature = "descriptive-errors"))]
    use rstest::rstest;
    use std::io::Cursor;

    use super::*;
    use crate::{native_endian, reader::Reader};

    static ENDIAN: Endian = Endian::new();

    /// A little-endian field in `Msb0`, read from a reader, gives what
    /// `DekuRead::read` gives from the same bits, for each width of the type,
    /// each bit offset in a byte, and inputs of several bit patterns. The reader
    /// then has read the same bits, and the next read gives the same value.
    #[cfg(feature = "bits")]
    macro_rules! le_msb0_matches_bitslice {
        ($name:ident, $typ:ty) => {
            #[test]
            fn $name() {
                const WIDTH: usize = BitSize::of::<$typ>().0;
                let patterns: [fn(usize) -> u8; 4] = [
                    |i| (i as u8).wrapping_mul(37) ^ 0xa5,
                    |_| 0xff,
                    |i| if i % 2 == 0 { 0x80 } else { 0x01 },
                    |i| (i as u8).wrapping_mul(0x9d).rotate_left(3),
                ];
                for pattern in patterns {
                    let input: Vec<u8> = (0..16).map(pattern).collect();
                    let all = input.view_bits::<Msb0>();
                    for offset in 0..8 {
                        for bits in 1..=WIDTH.min(64) {
                            let slice = &all[offset..];
                            let (_, expected) = <$typ as DekuRead<'_, (Endian, BitSize)>>::read(
                                slice,
                                (Endian::Little, BitSize(bits)),
                            )
                            .unwrap();
                            let next = slice[bits..bits + 3].load_be::<u8>();

                            for with_order in [false, true] {
                                let mut cursor = Cursor::new(&input[..]);
                                let mut reader = Reader::new(&mut cursor);
                                reader.skip_bits(offset, Order::Msb0).unwrap();
                                let value = if with_order {
                                    <$typ>::from_reader_with_ctx(
                                        &mut reader,
                                        (Endian::Little, BitSize(bits), Order::Msb0),
                                    )
                                } else {
                                    <$typ>::from_reader_with_ctx(
                                        &mut reader,
                                        (Endian::Little, BitSize(bits)),
                                    )
                                }
                                .unwrap();
                                let context =
                                    format!("{bits} bits at {offset}, order {with_order}");
                                assert_eq!(
                                    value.to_le_bytes(),
                                    expected.to_le_bytes(),
                                    "{context}"
                                );
                                assert_eq!(reader.bits_read, offset + bits, "{context}");
                                let after = reader.read_bits_uint_msb0(3).unwrap() as u8;
                                assert_eq!(after, next, "{context}");
                            }
                        }
                    }
                }
            }
        };
    }

    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_u8_matches_bitslice, u8);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_u16_matches_bitslice, u16);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_u32_matches_bitslice, u32);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_u64_matches_bitslice, u64);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_u128_matches_bitslice, u128);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_i32_matches_bitslice, i32);
    #[cfg(feature = "bits")]
    le_msb0_matches_bitslice!(le_msb0_f64_matches_bitslice, f64);

    macro_rules! TestPrimitive {
        ($test_name:ident, $typ:ty, $input:expr, $expected:expr) => {
            #[test]
            fn $test_name() {
                let mut r = std::io::Cursor::new($input);
                let mut reader = Reader::new(&mut r);
                let res_read = <$typ>::from_reader_with_ctx(&mut reader, ENDIAN).unwrap();
                assert_eq!($expected, res_read);

                let mut writer = Writer::new(Cursor::new(vec![]));
                res_read.to_writer(&mut writer, ENDIAN).unwrap();
                assert_eq!($input, writer.inner.into_inner());
            }
        };
    }

    TestPrimitive!(test_u8, u8, vec![0xaau8], 0xaau8);
    TestPrimitive!(
        test_u16,
        u16,
        vec![0xabu8, 0xcd],
        native_endian!(0xcdab_u16)
    );
    TestPrimitive!(
        test_u32,
        u32,
        vec![0xabu8, 0xcd, 0xef, 0xbe],
        native_endian!(0xbeefcdab_u32)
    );
    TestPrimitive!(
        test_u64,
        u64,
        vec![0xabu8, 0xcd, 0xef, 0xbe, 0xab, 0xcd, 0xfe, 0xc0],
        native_endian!(0xc0fecdabbeefcdab_u64)
    );
    TestPrimitive!(
        test_u128,
        u128,
        vec![
            0xabu8, 0xcd, 0xef, 0xbe, 0xab, 0xcd, 0xfe, 0xc0, 0xab, 0xcd, 0xef, 0xbe, 0xab, 0xcd,
            0xfe, 0xc0
        ],
        native_endian!(0xc0fecdabbeefcdabc0fecdabbeefcdab_u128)
    );
    TestPrimitive!(
        test_usize,
        usize,
        vec![0xabu8, 0xcd, 0xef, 0xbe, 0xab, 0xcd, 0xfe, 0xc0],
        if core::mem::size_of::<usize>() == 8 {
            native_endian!(0xc0fecdabbeefcdab_usize)
        } else {
            native_endian!(0xbeefcdab_usize)
        }
    );
    TestPrimitive!(test_i8, i8, vec![0xfbu8], -5);
    TestPrimitive!(test_i16, i16, vec![0xfdu8, 0xfe], native_endian!(-259_i16));
    TestPrimitive!(
        test_i32,
        i32,
        vec![0x02u8, 0x3f, 0x01, 0xef],
        native_endian!(-0x10fec0fe_i32)
    );
    TestPrimitive!(
        test_i64,
        i64,
        vec![0x02u8, 0x3f, 0x01, 0xef, 0x01, 0x3f, 0x01, 0xef],
        native_endian!(-0x10fec0fe10fec0fe_i64)
    );
    TestPrimitive!(
        test_i128,
        i128,
        vec![
            0x02u8, 0x3f, 0x01, 0xef, 0x01, 0x3f, 0x01, 0xef, 0x01, 0x3f, 0x01, 0xef, 0x01, 0x3f,
            0x01, 0xef
        ],
        native_endian!(-0x10fec0fe10fec0fe10fec0fe10fec0fe_i128)
    );
    TestPrimitive!(
        test_isize,
        isize,
        vec![0x02u8, 0x3f, 0x01, 0xef, 0x01, 0x3f, 0x01, 0xef],
        if core::mem::size_of::<isize>() == 8 {
            native_endian!(-0x10fec0fe10fec0fe_isize)
        } else {
            native_endian!(-0x10fec0fe_isize)
        }
    );
    TestPrimitive!(
        test_f32,
        f32,
        vec![0xa6u8, 0x9b, 0xc4, 0xbb],
        native_endian!(-0.006_f32)
    );
    TestPrimitive!(
        test_f64,
        f64,
        vec![0xfau8, 0x7e, 0x6a, 0xbc, 0x74, 0x93, 0x78, 0xbf],
        native_endian!(-0.006_f64)
    );

    #[cfg(all(feature = "bits", feature = "descriptive-errors"))]
    #[rstest(input, endian, bit_size, expected, expected_rest_bits, expected_rest_bytes,
        case::normal([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Little, Some(32), 0xAABB_CCDD, bits![u8, Msb0;], &[]),
        case::normal([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Big, Some(32), 0xDDCC_BBAA, bits![u8, Msb0;], &[]),
        case::normal_bits_12_le([0b1001_0110, 0b1110_0000, 0xCC, 0xDD ].as_ref(), Endian::Little, Some(12), 0b1110_1001_0110, bits![u8, Msb0; 0, 0, 0, 0], &[0xcc, 0xdd]),
        case::normal_bits_12_be([0b1001_0110, 0b1110_0000, 0xCC, 0xDD ].as_ref(), Endian::Big, Some(12), 0b1001_0110_1110, bits![u8, Msb0; 0, 0, 0, 0], &[0xcc, 0xdd]),
        case::normal_bit_6([0b1001_0110].as_ref(), Endian::Little, Some(6), 0b1001_01, bits![u8, Msb0; 1, 0,], &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 32 })")]
        case::not_enough_data([].as_ref(), Endian::Little, Some(32), 0xFF, bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 32 })")]
        case::not_enough_data([0xAA, 0xBB].as_ref(), Endian::Little, Some(32), 0xFF, bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 32 bits cannot hold 64 bits\")")] // This will end up in ByteSize b/c 64 % 8 == 0
        case::too_much_data([0xAA, 0xBB, 0xCC, 0xDD, 0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(64), 0xFF, bits![u8, Msb0;], &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 32 bits cannot hold 63 bits\")")] // This will end up staying BitSize
        case::too_much_data([0xAA, 0xBB, 0xCC, 0xDD, 0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(63), 0xFF, bits![u8, Msb0;], &[]),
    )]
    fn test_bit_read(
        input: &[u8],
        endian: Endian,
        bit_size: Option<usize>,
        expected: u32,
        expected_rest_bits: &BitSlice<u8, Msb0>,
        expected_rest_bytes: &[u8],
    ) {
        let mut cursor = std::io::Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let res_read = match bit_size {
            Some(bit_size) => {
                u32::from_reader_with_ctx(&mut reader, (endian, BitSize(bit_size))).unwrap()
            }
            None => u32::from_reader_with_ctx(&mut reader, endian).unwrap(),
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

    #[cfg(feature = "descriptive-errors")]
    #[rstest(input, endian, byte_size, expected, expected_rest_bytes,
        case::normal_be([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Big, Some(4), 0xDDCC_BBAA, &[]),
        case::normal_le([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Little, Some(4), 0xAABB_CCDD, &[]),
        case::normal_be([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Big, Some(3), 0x00DDCC_BB, &[0xaa]),
        case::normal_be([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Little, Some(3), 0x00BB_CCDD, &[0xaa]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 32 })")]
        case::not_enough_data([].as_ref(), Endian::Little, Some(4), 0xFF, &[]),
        #[should_panic(expected = "Incomplete(NeedSize { bits: 32 })")]
        case::not_enough_data([0xAA, 0xBB].as_ref(), Endian::Little, Some(4), 0xFF, &[]),
        #[should_panic(expected = "Parse(\"too much data: container of 4 bytes cannot hold 8 bytes\")")]
        case::too_much_data([0xAA, 0xBB, 0xCC, 0xDD, 0xAA, 0xBB, 0xCC, 0xDD].as_ref(), Endian::Little, Some(8), 0xFF, &[]),
    )]
    fn test_byte_read(
        input: &[u8],
        endian: Endian,
        byte_size: Option<usize>,
        expected: u32,
        expected_rest_bytes: &[u8],
    ) {
        let mut cursor = std::io::Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);

        // test both Read &[u8] and Read BitVec
        let res_read = match byte_size {
            Some(byte_size) => {
                u32::from_reader_with_ctx(&mut reader, (endian, ByteSize(byte_size))).unwrap()
            }
            None => u32::from_reader_with_ctx(&mut reader, endian).unwrap(),
        };
        assert_eq!(expected, res_read);

        let mut buf = vec![];
        cursor.read_to_end(&mut buf).unwrap();
        assert_eq!(expected_rest_bytes, buf);
    }

    #[cfg(all(feature = "bits", feature = "descriptive-errors"))]
    #[rstest(input, endian, bit_size, expected, expected_leftover,
        case::normal_le(0xDDCC_BBAA, Endian::Little, None, vec![0xAA, 0xBB, 0xCC, 0xDD], vec![]),
        case::normal_be(0xDDCC_BBAA, Endian::Big, None, vec![0xDD, 0xCC, 0xBB, 0xAA], vec![]),
        case::bit_size_be_smaller(0x03AB, Endian::Big, Some(10), vec![0b11_1010_10], vec![true, true]),
        #[should_panic(expected = "InvalidParam(\"bit size is larger than input: 100 exceeds 32\")")]
        case::bit_size_le_bigger(0x03AB, Endian::Little, Some(100), vec![0xAB, 0b11_000000], vec![true, true]),
        #[should_panic(expected = "InvalidParam(\"bit size of input is larger than requested size: 10 exceeds 5\")")]
        case::bit_size_larger(0x03AB, Endian::Little, Some(5), vec![], vec![]),
    )]
    fn test_bit_writer(
        input: u32,
        endian: Endian,
        bit_size: Option<usize>,
        expected: Vec<u8>,
        expected_leftover: Vec<bool>,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        match bit_size {
            Some(bit_size) => input
                .to_writer(&mut writer, (endian, BitSize(bit_size)))
                .unwrap(),
            None => input.to_writer(&mut writer, endian).unwrap(),
        };
        assert_eq!(expected_leftover, writer.rest());
        assert_eq!(expected, writer.inner.into_inner());
    }

    #[cfg(feature = "descriptive-errors")]
    #[rstest(input, endian, byte_size, expected,
        case::normal_le(0xDDCC_BBAA, Endian::Little, None, vec![0xAA, 0xBB, 0xCC, 0xDD]),
        case::normal_be(0xDDCC_BBAA, Endian::Big, None, vec![0xDD, 0xCC, 0xBB, 0xAA]),
        case::byte_size_be_smaller(0x00FFABAA, Endian::Big, Some(2), vec![0xab, 0xaa]),
        #[should_panic(expected = "InvalidParam(\"byte size is larger than input: 10 exceeds 4\")")]
        case::byte_size_le_bigger(0x03AB, Endian::Little, Some(10), vec![0xAB, 0b11_000000]),
    )]
    fn test_byte_writer(input: u32, endian: Endian, byte_size: Option<usize>, expected: Vec<u8>) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        match byte_size {
            Some(byte_size) => input
                .to_writer(&mut writer, (endian, ByteSize(byte_size)))
                .unwrap(),
            None => input.to_writer(&mut writer, endian).unwrap(),
        };
        assert_hex::assert_eq_hex!(expected, writer.inner.into_inner());
    }

    #[cfg(feature = "bits")]
    #[rstest(input, endian, bit_size, expected, expected_write,
        case::normal([0xDD, 0xCC, 0xBB, 0xAA].as_ref(), Endian::Little, Some(32), 0xAABB_CCDD, vec![0xDD, 0xCC, 0xBB, 0xAA]),
    )]
    fn test_bit_read_write(
        input: &[u8],
        endian: Endian,
        bit_size: Option<usize>,
        expected: u32,
        expected_write: Vec<u8>,
    ) {
        let mut cursor = std::io::Cursor::new(input);
        let mut reader = Reader::new(&mut cursor);
        let res_read = match bit_size {
            Some(bit_size) => {
                u32::from_reader_with_ctx(&mut reader, (endian, BitSize(bit_size))).unwrap()
            }
            None => u32::from_reader_with_ctx(&mut reader, endian).unwrap(),
        };
        assert_eq!(expected, res_read);

        let mut writer = Writer::new(Cursor::new(vec![]));
        match bit_size {
            Some(bit_size) => res_read
                .to_writer(&mut writer, (endian, BitSize(bit_size)))
                .unwrap(),
            None => res_read.to_writer(&mut writer, endian).unwrap(),
        };
        assert_hex::assert_eq_hex!(expected_write, writer.inner.into_inner());
    }

    #[cfg(feature = "bits")]
    #[rstest(
        endian,
        order,
        bit_size,
        value,
        expected,
        case::little_lsb_short(Endian::Little, Order::Lsb0, 5, 0x0b_u16, vec![0x0b]),
        case::little_msb_short(Endian::Little, Order::Msb0, 5, 0x0b_u16, vec![0x58]),
        case::big_lsb_short(Endian::Big, Order::Lsb0, 5, 0x0b_u16, vec![0x0b]),
        case::big_msb_short(Endian::Big, Order::Msb0, 5, 0x0b_u16, vec![0x58]),
        case::little_lsb_unaligned(
            Endian::Little,
            Order::Lsb0,
            12,
            0x0abc_u16,
            vec![0xbc, 0x0a]
        ),
        case::little_msb_unaligned(
            Endian::Little,
            Order::Msb0,
            12,
            0x0abc_u16,
            vec![0xbc, 0xa0]
        ),
        case::big_lsb_unaligned(Endian::Big, Order::Lsb0, 13, 0x1001_u16, vec![0x10, 0x01]),
        case::big_msb_unaligned(Endian::Big, Order::Msb0, 12, 0x0abc_u16, vec![0xab, 0xc0]),
        case::little_lsb_full(Endian::Little, Order::Lsb0, 16, 0xabcd_u16, vec![0xcd, 0xab]),
        case::little_msb_full(Endian::Little, Order::Msb0, 16, 0xabcd_u16, vec![0xcd, 0xab]),
        case::big_lsb_full(Endian::Big, Order::Lsb0, 16, 0xabcd_u16, vec![0xab, 0xcd]),
        case::big_msb_full(Endian::Big, Order::Msb0, 16, 0xabcd_u16, vec![0xab, 0xcd]),
        case::big_msb_zero(Endian::Big, Order::Msb0, 5, 0_u16, vec![0x00])
    )]
    fn test_bit_read_write_orders(
        endian: Endian,
        order: Order,
        bit_size: usize,
        value: u16,
        expected: Vec<u8>,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        value
            .to_writer(&mut writer, (endian, BitSize(bit_size), order))
            .unwrap();
        writer.finalize().unwrap();
        let encoded = writer.inner.into_inner();
        assert_eq!(expected, encoded);

        let mut reader = Reader::new(Cursor::new(encoded));
        let decoded =
            u16::from_reader_with_ctx(&mut reader, (endian, BitSize(bit_size), order)).unwrap();
        assert_eq!(value, decoded);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn test_bit_size_order_forwarder_roundtrip() {
        let value = 0x1234_u16;
        let mut writer = Writer::new(Cursor::new(vec![]));
        value
            .to_writer(&mut writer, (BitSize(16), Order::Msb0))
            .unwrap();
        writer.finalize().unwrap();

        let encoded = writer.inner.into_inner();
        let expected = if cfg!(target_endian = "little") {
            [0x34, 0x12]
        } else {
            [0x12, 0x34]
        };
        assert_eq!(encoded, expected);
        let mut reader = Reader::new(Cursor::new(encoded));
        let decoded = u16::from_reader_with_ctx(&mut reader, (BitSize(16), Order::Msb0)).unwrap();
        assert_eq!(value, decoded);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn test_ordered_unsigned_big_msb_after_lsb0_leftover() {
        let mut writer = Writer::new(Cursor::new(vec![]));
        0b101_u8
            .to_writer(&mut writer, (Endian::Little, BitSize(3), Order::Lsb0))
            .unwrap();
        0x1a_u16
            .to_writer(&mut writer, (Endian::Big, BitSize(5), Order::Msb0))
            .unwrap();
        writer.finalize().unwrap();

        let encoded = writer.inner.into_inner();
        assert_eq!(encoded, [0xd5]);
        let mut reader = Reader::new(Cursor::new(encoded));
        assert_eq!(
            u8::from_reader_with_ctx(&mut reader, (Endian::Little, BitSize(3), Order::Lsb0))
                .unwrap(),
            0b101
        );
        assert_eq!(
            u16::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(5), Order::Msb0)).unwrap(),
            0x1a
        );
    }

    #[cfg(feature = "bits")]
    #[rstest(
        endian,
        value,
        bit_size,
        expected,
        case::little_negative(Endian::Little, -11_i16, 5, vec![0xa8]),
        case::big_negative(Endian::Big, -11_i16, 5, vec![0xa8]),
        case::little_positive(Endian::Little, 11_i16, 5, vec![0x58]),
        case::big_positive(Endian::Big, 11_i16, 5, vec![0x58]),
        case::little_full(Endian::Little, -100_i16, 16, vec![0x9c, 0xff]),
        case::big_full(Endian::Big, -100_i16, 16, vec![0xff, 0x9c]),
    )]
    fn test_signed_bit_read_write(endian: Endian, value: i16, bit_size: usize, expected: Vec<u8>) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        value
            .to_writer(&mut writer, (endian, BitSize(bit_size)))
            .unwrap();
        writer.finalize().unwrap();
        let encoded = writer.inner.into_inner();
        assert_eq!(expected, encoded);

        let mut reader = Reader::new(Cursor::new(encoded));
        let decoded = i16::from_reader_with_ctx(&mut reader, (endian, BitSize(bit_size))).unwrap();
        assert_eq!(value, decoded);
    }

    #[cfg(feature = "bits")]
    #[rstest(
        endian,
        order,
        value,
        bit_size,
        expected,
        case::little_lsb_short(Endian::Little, Order::Lsb0, 11_i16, 5, vec![0x0b]),
        case::little_msb_short(Endian::Little, Order::Msb0, 11_i16, 5, vec![0x58]),
        case::big_lsb_short(Endian::Big, Order::Lsb0, 11_i16, 5, vec![0x0b]),
        case::big_msb_short(Endian::Big, Order::Msb0, 11_i16, 5, vec![0x58]),
        case::big_msb_full(Endian::Big, Order::Msb0, -100_i16, 16, vec![0xff, 0x9c]),
        case::little_lsb_negative(Endian::Little, Order::Lsb0, -1_i16, 1, vec![0x01])
    )]
    fn test_ordered_signed_bit_read_write(
        endian: Endian,
        order: Order,
        value: i16,
        bit_size: usize,
        expected: Vec<u8>,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        value
            .to_writer(&mut writer, (endian, BitSize(bit_size), order))
            .unwrap();
        writer.finalize().unwrap();
        let encoded = writer.inner.into_inner();
        assert_eq!(expected, encoded);

        let mut reader = Reader::new(Cursor::new(encoded));
        let decoded =
            i16::from_reader_with_ctx(&mut reader, (endian, BitSize(bit_size), order)).unwrap();
        assert_eq!(value, decoded);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn test_ordered_signed_short_read_sign_extends() {
        let mut reader = Reader::new(Cursor::new([0xa8]));
        let decoded =
            i16::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(5), Order::Msb0)).unwrap();
        assert_eq!(decoded, -11);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn test_ordered_unsigned_bit_reader_rejects_oversized_size() {
        let mut reader = Reader::new(Cursor::new([]));
        let result =
            u32::from_reader_with_ctx(&mut reader, (Endian::Big, BitSize(33), Order::Msb0));
        assert!(matches!(result, Err(DekuError::Parse(_))));
    }

    #[test]
    fn test_ordered_signed_byte_reader_rejects_oversized_size() {
        let mut reader = Reader::new(Cursor::new([]));
        let result =
            i32::from_reader_with_ctx(&mut reader, (Endian::Big, ByteSize(5), Order::Lsb0));
        assert!(matches!(result, Err(DekuError::Parse(_))));
    }

    #[cfg(feature = "bits")]
    #[rstest(
        value,
        endian,
        bit_size,
        order,
        case::big_msb_value_exceeds_size(0x08_u8, Endian::Big, 3, Order::Msb0),
        case::bit_size_exceeds_type(0x00_u8, Endian::Little, 9, Order::Lsb0),
        case::little_lsb_value_exceeds_size(0x08_u8, Endian::Little, 3, Order::Lsb0)
    )]
    fn test_u8_bit_writer_rejects_invalid_bit_sizes(
        value: u8,
        endian: Endian,
        bit_size: usize,
        order: Order,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        let result = value.to_writer(&mut writer, (endian, BitSize(bit_size), order));
        assert!(matches!(result, Err(DekuError::InvalidParam(_))));
    }

    #[cfg(feature = "bits")]
    #[rstest(
        value,
        endian,
        bit_size,
        order,
        case::bit_size_exceeds_type(0_u32, Endian::Little, 33, Order::Lsb0),
        case::little_lsb_value_exceeds_size(0x10_u32, Endian::Little, 4, Order::Lsb0),
        case::big_lsb_value_exceeds_size(0x10_u32, Endian::Big, 4, Order::Lsb0),
        case::big_msb_value_exceeds_size(0x10_u32, Endian::Big, 4, Order::Msb0)
    )]
    fn test_ordered_unsigned_bit_writer_rejects_invalid_bit_sizes(
        value: u32,
        endian: Endian,
        bit_size: usize,
        order: Order,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        let result = value.to_writer(&mut writer, (endian, BitSize(bit_size), order));
        assert!(matches!(result, Err(DekuError::InvalidParam(_))));
    }

    #[cfg(feature = "bits")]
    #[rstest(value, endian, bit_size,
        case::bit_size_exceeds_type(0_i32, Endian::Little, 33),
        case::little_positive(8_i32, Endian::Little, 3),
        case::little_negative(-8_i32, Endian::Little, 3),
        case::big_positive(8_i32, Endian::Big, 3),
        case::big_negative(-8_i32, Endian::Big, 3),
    )]
    fn test_signed_bit_writer_rejects_invalid_bit_sizes(
        value: i32,
        endian: Endian,
        bit_size: usize,
    ) {
        let mut writer = Writer::new(Cursor::new(vec![]));
        let result = value.to_writer(&mut writer, (endian, BitSize(bit_size)));
        assert!(matches!(result, Err(DekuError::InvalidParam(_))));
    }

    #[test]
    fn test_u8_byte_size_writer_forwarders() {
        let mut writer = Writer::new(Cursor::new(vec![]));
        0xab_u8
            .to_writer(&mut writer, (Endian::Little, ByteSize(1)))
            .unwrap();
        assert_eq!(writer.inner.into_inner(), [0xab]);

        let mut writer = Writer::new(Cursor::new(vec![]));
        0xcd_u8
            .to_writer(&mut writer, (Endian::Big, ByteSize(1), Order::Lsb0))
            .unwrap();
        assert_eq!(writer.inner.into_inner(), [0xcd]);
    }

    #[cfg(feature = "bits")]
    macro_rules! TestSignExtending {
        ($test_name:ident, $typ:ty) => {
            #[test]
            fn $test_name() {
                let slice = [0b10101_000].as_slice();
                let mut cursor = std::io::Cursor::new(slice);
                let mut reader = Reader::new(&mut cursor);
                let res_read =
                    <$typ>::from_reader_with_ctx(&mut reader, (Endian::Little, BitSize(5)))
                        .unwrap();
                assert_eq!(-11, res_read);
            }
        };
    }

    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_i8, i8);
    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_i16, i16);
    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_i32, i32);
    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_i64, i64);
    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_i128, i128);
    #[cfg(feature = "bits")]
    TestSignExtending!(test_sign_extend_isize, isize);

    #[cfg(feature = "bits")]
    macro_rules! TestSignExtendingPanic {
        ($test_name:ident, $typ:ty, $size:expr) => {
            #[test]
            fn $test_name() {
                let slice = [0b10101_000].as_slice();
                let mut cursor = std::io::Cursor::new(slice);
                let mut reader = Reader::new(&mut cursor);
                let res_read =
                    <$typ>::from_reader_with_ctx(&mut reader, (Endian::Little, BitSize($size + 1)));
                assert_eq!(
                    deku_error!(
                        DekuError::Parse,
                        "too much data",
                        "container of {} bits cannot hold {} bits",
                        $size,
                        $size + 1
                    ),
                    res_read.err().unwrap()
                );
            }
        };
    }

    #[cfg(feature = "bits")]
    TestSignExtendingPanic!(test_sign_extend_i8_panic, i8, 8);
    #[cfg(feature = "bits")]
    TestSignExtendingPanic!(test_sign_extend_i16_panic, i16, 16);
    #[cfg(feature = "bits")]
    TestSignExtendingPanic!(test_sign_extend_i32_panic, i32, 32);
    #[cfg(feature = "bits")]
    TestSignExtendingPanic!(test_sign_extend_i64_panic, i64, 64);
    #[cfg(feature = "bits")]
    TestSignExtendingPanic!(test_sign_extend_i128_panic, i128, 128);

    // Regression: sub-width byte-aligned signed reads must sign-extend (ByteSize path).
    #[test]
    fn test_sign_extend_bytesize_i32_negative() {
        // 3-byte LE encoding of -100
        let mut cursor = std::io::Cursor::new([0x9C_u8, 0xFF, 0xFF]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -100_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Little, ByteSize(3))).unwrap()
        );

        // 3-byte BE encoding of -100
        let mut cursor = std::io::Cursor::new([0xFF_u8, 0xFF, 0x9C]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -100_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Big, ByteSize(3))).unwrap()
        );
    }

    #[test]
    fn test_sign_extend_bytesize_i32_min() {
        // 3-byte LE encoding of -8388608 (0x800000 sign-extended)
        let mut cursor = std::io::Cursor::new([0x00_u8, 0x00, 0x80]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -8388608_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Little, ByteSize(3))).unwrap()
        );

        // 3-byte BE encoding of -8388608
        let mut cursor = std::io::Cursor::new([0x80_u8, 0x00, 0x00]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -8388608_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Big, ByteSize(3))).unwrap()
        );
    }

    // A runtime-computed `bytes` of 0 must keep reading nothing and yield 0,
    // not overflow the sign-extension shift.
    #[test]
    fn test_sign_extend_bytesize_zero() {
        let mut cursor = std::io::Cursor::new([0x01_u8, 0x02]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            0_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Little, ByteSize(0))).unwrap()
        );

        let mut cursor = std::io::Cursor::new([0x01_u8, 0x02]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            0_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Big, ByteSize(0))).unwrap()
        );
    }

    // Full-width reads take shift == 0 and must round-trip unchanged.
    #[test]
    fn test_sign_extend_bytesize_full_width() {
        let mut cursor = std::io::Cursor::new([0x9C_u8, 0xFF, 0xFF, 0xFF]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -100_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Little, ByteSize(4))).unwrap()
        );

        let mut cursor = std::io::Cursor::new([0xFF_u8, 0xFF, 0xFF, 0x9C]);
        let mut reader = Reader::new(&mut cursor);
        assert_eq!(
            -100_i32,
            i32::from_reader_with_ctx(&mut reader, (Endian::Big, ByteSize(4))).unwrap()
        );
    }
}
