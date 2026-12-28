# Changelog

## [Unreleased]

### Breaking Changes

- A big-endian `Lsb0` field of more than 8 bits and fewer bits than its type is
  now written 8 bits at a time from its most significant bit, with the low
  `bits % 8` bits last, and read the same way. Before, the read could give a value
  wider than the field, and the write lost bits, so most values did not read back
- An `Lsb0` integer of whole bytes that starts inside a byte is now written where the
  reader reads it. Before, its bytes went ahead of the bits that were already in the
  byte, so most such values did not read back

### Fixed

- Allow `assert` and `assert_eq` on a `temp` field with a `temp_value`, and
  `assert_eq` on a `temp` field without one. On write, `temp_value` now runs
  before the field's assertions. Move checks that guard the calculation to
  earlier fields.
  ([#717](https://github.com/sharksforarms/deku/pull/717))
- `Writer`: a change of bit order inside a byte now writes the bits where the
  reader reads them. `Msb0` bits fill the free bits of the byte from the top, and
  `Lsb0` bits fill them from the bottom. Before, most such writes did not read back
- `Reader`: a seek from the current position, as `seek_from_current` makes, after
  an `Lsb0` read that ends inside a byte now keeps the place in the byte. Before,
  the next read gave bits that were already read
- `Writer`: a seek with bits waiting to be written now writes them first, with the
  rest of their byte as zero, and a seek from the current position keeps the
  place in the byte. Before, the seek dropped the bits
- A `count` that is larger than the input can hold now fails with `Incomplete` for
  each `Vec`, `HashMap` and `HashSet`. Before, a read could panic or abort,
  because it reserved memory for the whole `count` first
- A `Vec<u8>` with a `count` now uses its `bits` and its bit order. Before, one with
  `bits` read whole bytes, and an `Msb0` one that started inside a byte read wrong
  values
- A `Vec<u8>` with a `count` now reads the last byte of a `read_all` list, and fails
  with `Incomplete` after a seek past the end. Before, the first failed and the
  second could panic or abort

### Other

- A `count` field of `Vec<T>`, where `T` is a primitive of whole bytes such
  as `u16` or `f32` with no `bits`, `bytes`, `ctx` or `bit_order`, is read in
  one read per 256 bytes, in place of one read per element
- A little-endian bit field in `Msb0`, the default bit order, is read as an
  integer, as a big-endian one is, in place of one bit at a time through a
  `BitSlice`
- `DekuRead` can read adjacent whole-byte integers together in groups of
  up to 64 bytes. Fields must share the same byte order and use `Msb0`.
  A context variable such as `endian` can be shared. An expression such
  as `next_endian()` still runs once per field. On short input, `Incomplete`
  may report the size of the entire group.
- `DekuRead` can read a group of packed fields with one `read_exact` call
  when their literal widths add up to whole bytes and the reader has
  no buffered input.
- Big-endian `Msb0` bit runs now support literal `pad_bits_before` and
  `pad_bits_after` values below eight bits. Larger
  values keep the field out of the run so the reader can still seek.
- The `Msb0` integer reader uses a `u64` accumulator for reads of up to
  56 bits. `skip_bits` uses this path for skips shorter than a byte.
- `DekuRead` can use a compile-time bit count for big-endian `Msb0` enum
  IDs declared with a literal `bits` value.
- The `Msb0` integer writer uses `to_be_bytes` to write all complete bytes
  together. `Writer::finalize` skips padding when no bits are pending.
- A run of adjacent little-endian `Lsb0` bit fields of whole bytes is read
  as one little-endian integer where no bits are left over. A 32-bit word of
  seven fields reads about 3000 times faster than through its fields, and is
  written as one integer where no bits wait to be written
- Such a run also serves fields whose `endian` or `bit_order` is a `ctx`
  parameter. The run checks the order at run time, and where it is not
  little-endian `Lsb0`, it reads or writes through its fields
- `Writer::is_aligned`, whether the next write starts on a byte boundary
- A field with `assert` or `assert_eq` can end a read run or start a write
  run. This keeps assertions in field order, so an earlier I/O error takes
  precedence over a later assertion. Assertions that use the reader, writer
  or current offset still require individual field handling.
- A bit run of whole bytes on a writer at a byte boundary is written with one
  call, and `to_slice` writes through `writer::SliceWriter`, whose fixed-size
  writes copy with a load and a store
- A `read_all` field of `Vec<u8>` is read in one call to `read_to_end` where
  no bits are left over, in place of one read per byte
- `from_bytes` reads through a closure of its own, which stays inlined where
  other code also reads the type through a `Cursor<&[u8]>`

### Added

- `DekuBitField` derives for a struct of bit fields, and for an enum whose
  variants hold bit fields of the same width, so that these too join a run
- A `bit_field` with a literal `pad_bits_before` or `pad_bits_after` joins a
  run with its padding, alone or with other fields
- An enum whose id is a literal `bits`, whose every id names a variant, and
  whose variants hold only bit fields without assertions, reads its id and
  the bits of its narrowest variant in one read, then the bits a wider
  variant has left in a second

## [0.21.0](https://github.com/sharksforarms/deku/compare/deku-v0.20.3...deku-v0.21.0) - 2026-12-06

### Breaking Changes

- Replace `Reader::end()` with `Reader::try_end() -> Result<bool, DekuError>`.
  Use `reader.try_end()?` when the caller can propagate the error. Bit reads
  and `read_all` now propagate non-EOF I/O errors.
  ([#689](https://github.com/sharksforarms/deku/pull/689))
- Raise the minimum supported Rust version from 1.82 to 1.88. Deku now uses
  Rust edition 2024.
  ([#667](https://github.com/sharksforarms/deku/pull/667), [#680](https://github.com/sharksforarms/deku/pull/680))
- `ReadExact` for `Vec<u8>`, including the optimized `count` path, now seeks
  to the end to check the available length before allocating. Reads that
  previously worked with `NoSeek` now fail on that path. With `std` disabled,
  `NoSeek` panics on this seek.
  ([#659](https://github.com/sharksforarms/deku/pull/659))
- An `Order` parameter in `ctx` now supplies the bit order when the type has
  no explicit `bit_order`. Set `bit_order` explicitly if the previous behavior
  relied on the default order.
  ([#660](https://github.com/sharksforarms/deku/pull/660))
- Derives with the `bits` feature disabled now reject fields that combine
  `read_all` with `count`, `until`, or `bytes_read`. Use one read limit per field.
  ([#689](https://github.com/sharksforarms/deku/pull/689))

### Added

- Use `skip(read)` or `skip(write)` to skip a field in only one direction.
  ([#648](https://github.com/sharksforarms/deku/pull/648))
- Add extra bounds to derived implementations with `bound`, or target a
  specific derive with `read_bound`, `write_bound`, or `size_bound`.
  ([#685](https://github.com/sharksforarms/deku/pull/685))
- Derive `DekuBitField` for compatible enums, such as flags, and mark fields
  with `bit_field` to include them in a run of adjacent bit fields.
  ([#694](https://github.com/sharksforarms/deku/pull/694))

### Fixed

- Read little-endian fields in `Lsb0` order correctly when they cross byte
  boundaries.
  ([#657](https://github.com/sharksforarms/deku/pull/657))
- Preserve byte order when an `Lsb0` write ends on a byte boundary and an
  `Msb0` write follows.
  ([#677](https://github.com/sharksforarms/deku/pull/677))
- Keep `Reader::bits_read` in sync after seeks and preserve buffered state in
  `Reader` and `Writer` when querying the stream position.
  ([#661](https://github.com/sharksforarms/deku/pull/661), [#679](https://github.com/sharksforarms/deku/pull/679))
- Make `Reader::skip_bits` account for buffered bytes and preserve the bit
  offset on relative seeks from an unaligned position.
  ([#690](https://github.com/sharksforarms/deku/pull/690))
- Honor the configured endianness when writing enum IDs through `id_pat`.
  When the caller supplies the ID, write the first field using its own
  attributes. These fixes can change the bytes emitted by affected enums.
  ([#664](https://github.com/sharksforarms/deku/pull/664), [#687](https://github.com/sharksforarms/deku/pull/687))
- Sign-extend byte-aligned signed values read into a wider integer type,
  such as a three-byte signed value read into an `i32`.
  ([#664](https://github.com/sharksforarms/deku/pull/664))
- Count the ID only once in `DekuSize` when an `id_pat` variant stores the ID
  in its first field.
  ([#670](https://github.com/sharksforarms/deku/pull/670))
- Exclude unconditionally skipped field values from `DekuSize` and remove the
  trait bound for those values. Their magic and padding still count.
  ([#707](https://github.com/sharksforarms/deku/pull/707))
- Generate `DekuContainerWrite` for enums even when the `bits` feature is
  disabled.
  ([#681](https://github.com/sharksforarms/deku/pull/681))
- Allow derives on enum variants whose fields are all marked `temp`.
  ([#697](https://github.com/sharksforarms/deku/pull/697))
- Return an error for nonzero bit offsets with `bits` disabled, and include
  error details when formatting `DekuError` without `std`.
  ([#689](https://github.com/sharksforarms/deku/pull/689))

### Performance

- Speed up bit field reads and writes by processing values as integers and
  batching eligible adjacent fields into a single operation.
  ([#666](https://github.com/sharksforarms/deku/pull/666), [#673](https://github.com/sharksforarms/deku/pull/673), [#677](https://github.com/sharksforarms/deku/pull/677))
- Read and write eligible `[u8; N]` fields in a single operation.
  ([#684](https://github.com/sharksforarms/deku/pull/684))

### New Contributors

Thanks to these first-time contributors:

- [@seritools](https://github.com/seritools) ([#637](https://github.com/sharksforarms/deku/pull/637))
- [@GrimOutlook](https://github.com/GrimOutlook) ([#657](https://github.com/sharksforarms/deku/pull/657))
- [@fbergero](https://github.com/fbergero) ([#659](https://github.com/sharksforarms/deku/pull/659))
- [@sachaw](https://github.com/sachaw) ([#660](https://github.com/sharksforarms/deku/pull/660))
- [@PedroDeSanti](https://github.com/PedroDeSanti) ([#661](https://github.com/sharksforarms/deku/pull/661))
- [@gusanthon](https://github.com/gusanthon) ([#664](https://github.com/sharksforarms/deku/pull/664))
- [@paolobarbolini](https://github.com/paolobarbolini) ([#667](https://github.com/sharksforarms/deku/pull/667))
- [@Simon-Calbert-Aerospacelab](https://github.com/Simon-Calbert-Aerospacelab) ([#677](https://github.com/sharksforarms/deku/pull/677))
- [@JakobHilf](https://github.com/JakobHilf) ([#679](https://github.com/sharksforarms/deku/pull/679))
- [@p-avital](https://github.com/p-avital) ([#685](https://github.com/sharksforarms/deku/pull/685))
- [@LeHonk](https://github.com/LeHonk) ([#697](https://github.com/sharksforarms/deku/pull/697))
- [@youdie006](https://github.com/youdie006) ([#707](https://github.com/sharksforarms/deku/pull/707))

## [0.20.3](https://github.com/sharksforarms/deku/compare/deku-v0.20.2...deku-v0.20.3) - 2026-01-15

### Fixed

- DekuSize: Add padding size calculation ([#640](https://github.com/sharksforarms/deku/pull/640))
- DekuSize: Add magic enum/struct field/top-level ([#639](https://github.com/sharksforarms/deku/pull/639))
- DekuSize: Disallow seek attributes for struct/enums and fields ([#638](https://github.com/sharksforarms/deku/pull/638))

## [0.20.2](https://github.com/sharksforarms/deku/compare/deku-v0.20.1...deku-v0.20.2) - 2025-11-25

### Other

- Fix recursive DekuSize impl ([#628](https://github.com/sharksforarms/deku/pull/628))

## [0.20.1](https://github.com/sharksforarms/deku/compare/deku-v0.20.0...deku-v0.20.1) - 2025-11-24

### Added

- Add DekuSize impl ([#618](https://github.com/sharksforarms/deku/pull/618))

### Other

- Uphold alignment requirements for use of Seek ([#625](https://github.com/sharksforarms/deku/pull/625))
- Improved documentation on how `endian` etc. interacts with `ctx` ([#623](https://github.com/sharksforarms/deku/pull/623))
- Lift alloc requirement for bits feature ([#614](https://github.com/sharksforarms/deku/pull/614))

## [0.20.0](https://github.com/sharksforarms/deku/compare/deku-v0.19.1...deku-v0.20.0) - 2025-10-15

### Fixed

- remove unsafe slice MaybeUninit::uninit().assume_init() ([#601](https://github.com/sharksforarms/deku/pull/601))

### Other

- update deps ([#612](https://github.com/sharksforarms/deku/pull/612))
- Fix #571: Add more documentation about ctx in the first example ([#574](https://github.com/sharksforarms/deku/pull/574))
- introduce release-plz
- Fix reading little endian fields in LSB order when not aligned to byte boundaries ([#604](https://github.com/sharksforarms/deku/pull/604))
- Ensure bits fit in container ([#598](https://github.com/sharksforarms/deku/pull/598))
- Fix big endian bit_order lsb writing ([#597](https://github.com/sharksforarms/deku/pull/597))
- Improve error message for id_type and missing repr ([#596](https://github.com/sharksforarms/deku/pull/596))
- Fix bit order padding logic in Writer::finalize and update tests ([#595](https://github.com/sharksforarms/deku/pull/595))
- Expose `alloc` as a selectable feature ([#582](https://github.com/sharksforarms/deku/pull/582))
- Removed duplicate `bits` entry from the 'List of attributes' section of attributes docs ([#588](https://github.com/sharksforarms/deku/pull/588))
- Fix DekuRead for #[repr(...)] enums constructed using `id` via `ctx` and whose variants assign discriminant values  ([#577](https://github.com/sharksforarms/deku/pull/577))
- Change arc/cow/cstring requirements from std to alloc ([#579](https://github.com/sharksforarms/deku/pull/579))
- deku_read: Use checked slice for remaining data ([#581](https://github.com/sharksforarms/deku/pull/581))
- Implements From<DekuError> for no_std_io::io::Error in no_std context ([#578](https://github.com/sharksforarms/deku/pull/578))
- Warnings and clippy fixes ([#575](https://github.com/sharksforarms/deku/pull/575))
- hashset: tests: Handle arbitrary iteration order of HashSet ([#573](https://github.com/sharksforarms/deku/pull/573))
- add map attribute to list ([#570](https://github.com/sharksforarms/deku/pull/570))
- Return empty vec for read_to_end ZST ([#566](https://github.com/sharksforarms/deku/pull/566))
- Bugfix/signed values in bitfields ([#565](https://github.com/sharksforarms/deku/pull/565))
- Fix writer dropping count of bytes written for unaligned writes ([#561](https://github.com/sharksforarms/deku/pull/561))
- Fix CString byte length reading ([#563](https://github.com/sharksforarms/deku/pull/563))

## Added

- The `alloc` feature, allowing use in environments lacking a heap [#582](https://github.com/sharksforarms/deku/pull/582)
- The `descriptive-errors` feature, replacing `no-assertion-string` [#582](https://github.com/sharksforarms/deku/pull/582)

## [0.19.1] - 2025-05-22

## Added
- Support IpAddr in nostd [#557](https://github.com/sharksforarms/deku/pull/557)

## Fixes
- Require repr when using enum discriminant to avoid panic [#554](https://github.com/sharksforarms/deku/pull/554)
- Fix and test of conditional temporary fields depending on conditional temporary fields (did not compile before). See [unittest](./tests/test_attributes/test_temp_value_with_cond.rs).

## [0.19.0] - 2025-02-07

## Features
### Added `bit_order` ([#483](https://github.com/sharksforarms/deku/pull/483/files))
After much development, `bit_order` is now a supported attribute! `Msb` is still the default bit-order for all operations,
but if you need `Lsb` ordering, deku now has you covered.

For example, the following is now possible:
```rs
# #[derive(Debug, DekuRead, DekuWrite, PartialEq)]
#[deku(bit_order = "lsb")] // <--
pub struct SquashfsV3 {
    #[deku(bits = "4")]
    inode_type: u8,
    #[deku(bits = "12")]
    mode: u16,
    uid: u8,
    guid: u8,
    mtime: u32,
    inode_number: u32,
}
let data: &[u8] = &[
//       inode_type
//     ╭-----------
//     |
//     |    mode
//    ╭+--------   ...and so on
//    ||    ||
//    vv    vv
    0x31, 0x12, 0x04, 0x05, 0x06, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00,
];
```

If you were using our internal `reader` the following changed. As well as the `leftover` field now containing ordering.
```diff
- reader.read_bytes(exact.0, &mut bytes)?;
+ reader.read_bytes(exact.0, &mut bytes, Order::Lsb0)?;
```

### Added bytes ctx for `CString` ([#497](https://github.com/sharksforarms/deku/pull/497))
```rs
#[derive(PartialEq, Debug, DekuRead, DekuWrite)]
pub struct Data {
    len: u8,
    #[deku(bytes = "*len as usize")]
    s: CString,
}
```

### Changed `id_pat` ([#540](https://github.com/sharksforarms/deku/pull/540))
The `id_pat` attribute has been restored to the behavior of `0.16.0`, removing the seek and re-read.

### Allow token streams for `bytes` attribute ([#489](https://github.com/sharksforarms/deku/pull/489))
```rs
# #[derive(Debug, PartialEq, DekuRead, DekuWrite)]
struct DekuTest {
    field_a_size: u8,
    #[deku(bytes = "*field_a_size as usize")]
    field_a: u32,
}
```

### Updates
* `Arc` support by [@vhdirk](https://github.com/vhdirk) ([#522](https://github.com/sharksforarms/deku/pull/522))
* Update `no-std-io2` to 0.9.0 and Updated `MSRV` to `1.81` ([#529](https://github.com/sharksforarms/deku/pull/529))
* Add field support for `magic` attribute ([#503](https://github.com/sharksforarms/deku/pull/503))
* Add `NoSeek` type for unseekable `Read` + `Write` impls ([#487](https://github.com/sharksforarms/deku/pull/487))
* Add performance specializations for `count` attribute + `Vec<u8>`([#481](https://github.com/sharksforarms/deku/pull/481))
* `Reader` may now take ownership of `Read + Seek` type. Thanks [@wgreenburg](https://github.com/wgreenburg) ([#521](https://github.com/sharksforarms/deku/pull/521)).


## Fixes
- Fix pad_* attributes in no_std ([#478](https://github.com/sharksforarms/deku/pull/478))
- Fix bug with id_pat and read_bytes_const ([#479](https://github.com/sharksforarms/deku/pull/479))
- Several fixes for scope and imports in proc-macros, thanks [@Serial-ATA](https://github.com/Serial-ATA) ([#541](https://github.com/sharksforarms/deku/pull/541), [#538](https://github.com/sharksforarms/deku/pull/538), [#539](https://github.com/sharksforarms/deku/pull/539))

## [0.18.0] - 2024-08-07

Usability
- Reading now requires `Seek`. Attributes such as `seek_from_start`, `seek_from_current`, `seek_from_end`, and `seek_rewind` were added to be able to control the position of the reader before reading a field ([#360](https://github.com/sharksforarms/deku/pull/360))
- Support added for unit structs ([#450](https://github.com/sharksforarms/deku/pull/450))
- `to_slice` was added to write an to a slice ([#461](https://github.com/sharksforarms/deku/pull/461))

Performance
- The use of bits parsing is now an optional feature. If bit-level parsing is not useful for your application, you can disable it to get some performance benefits. ([#446](https://github.com/sharksforarms/deku/pull/446))
- Performance of `read_all` was improved ([#441](https://github.com/sharksforarms/deku/pull/441))

Enum improvements
- Added `id_endian` attribute to specify the endianness of `id` ([#476](https://github.com/sharksforarms/deku/pull/476))
- Support for `bool` literals in enum `id` attribute ([#472](https://github.com/sharksforarms/deku/pull/472))
- `id_pat` attribute was re-introduced ([#454](https://github.com/sharksforarms/deku/pull/454))

## [0.17.0] - 2024-04-23

## Changes
- Bumped MSRV to `1.71` ([#438](https://github.com/sharksforarms/deku/pull/438))
- Add DekuWrite impl for `[T]` ([#416](https://github.com/sharksforarms/deku/pull/416))
- Add `no-assert-string` feature to remove panic string on failed assertion ([#405](https://github.com/sharksforarms/deku/pull/405))
- Add `read_all` attribute to read until `reader.end()` ([#387](https://github.com/sharksforarms/deku/pull/387))
- Changed edition to 2021 ([#389](https://github.com/sharksforarms/deku/pull/389))
- Refactored `logging` feature with massive usability increases ([#352](https://github.com/sharksforarms/deku/pull/352)), ([#355](https://github.com/sharksforarms/deku/pull/355))
- Bumped the `syn` library to 2.0, which required replacing `type` for Enums with `id_type` ([#386](https://github.com/sharksforarms/deku/pull/386))
```diff,rust
 #[derive(PartialEq, Debug, DekuRead, DekuWrite)]
-#[deku(type = "u8")]
+#[deku(id_type = "u8")]
 enum DekuTest {
     #[deku(id_pat = "_")]
     VariantC((u8, u8)),
 }
```

### Updated Reader API
- Changed API of reading to use `io::Read`, bringing massive performance and usability improvements ([#352](https://github.com/sharksforarms/deku/pull/352))
- Changed the trait `DekuRead` to `DekuReader`

For example:
```rust
use std::io::{Seek, SeekFrom, Read};
use std::fs::File;
use deku::prelude::*;

#[derive(Debug, DekuRead, DekuWrite, PartialEq, Eq, Clone, Hash)]
#[deku(endian = "big")]
struct EcHdr {
    magic: [u8; 4],
    version: u8,
    padding1: [u8; 3],
}

let mut file = File::options().read(true).open("file").unwrap();
let ec = EcHdr::from_reader((&mut file, 0)).unwrap();
```

- The more internal (with context) `read(..)` was replaced with `from_reader_with_ctx(..)`.
With the switch to internal streaming, the variables `deku::input`, `deku::input_bits`, and `deku::rest` are now not possible and were removed.
`deku::reader` is a replacement for some of the functionality.
See [examples/deku_input.rs](examples/deku_input.rs) for a new example of caching all reads.

Old:
```rust
#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
struct DekuTest {
    field_a: u8,

    #[deku(
        reader = "bit_flipper_read(*field_a, deku::rest, BitSize(8))",
    )]
    field_b: u8,
}

fn custom_read(
    field_a: u8,
    rest: &BitSlice<u8, Msb0>,
    bit_size: BitSize,
) -> Result<(&BitSlice<u8, Msb0>, u8), DekuError> {

    // read field_b, calling original func
    let (rest, value) = u8::read(rest, bit_size)?;

    Ok((rest, value))
}
```

New:
```rust
#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
struct DekuTest {
    field_a: u8,

    #[deku(
        reader = "bit_flipper_read(*field_a, deku::reader, BitSize(8))",
    )]
    field_b: u8,
}

fn custom_read<R: std::io::Read>(
    field_a: u8,
    reader: &mut Reader<R>,
    bit_size: BitSize,
) -> Result<u8, DekuError> {

    // read field_b, calling original func
    let value = u8::from_reader_with_ctx(reader, bit_size)?;

    Ok(value)
}
```

- With the addition of using `Read`, containing a byte slice with a reference is not supported:

Old
```rust
#[derive(PartialEq, Debug, DekuRead, DekuWrite)]
struct TestStruct<'a> {
    bytes: u8,

    #[deku(bytes_read = "bytes")]
    data: &'a [u8],
}
```

New
```rust
#[derive(PartialEq, Debug, DekuRead, DekuWrite)]
struct TestStruct {
    bytes: u8,

    #[deku(bytes_read = "bytes")]
    data: Vec<u8>,
}
```

- `id_pat` is now required to be the same type as stored id.
This also disallows using tuples for storing the id:

Old:
```rust
#[derive(PartialEq, Debug, DekuRead, DekuWrite)]
#[deku(id_type = "u8")]
enum DekuTest {
    #[deku(id_pat = "_")]
    VariantC((u8, u8)),
}
```

New:
```rust
#[derive(PartialEq, Debug, DekuRead, DekuWrite)]
#[deku(id_type = "u8")]
enum DekuTest {
    #[deku(id_pat = "_")]
    VariantC {
        id: u8,
        other: u8,
    },
}
```

- The feature `const_generics` was removed and is enabled by default.

### Updated Writer API
- Changed API of writing to use `io::Write`, bringing massive performance and usability improvements ([#355](https://github.com/sharksforarms/deku/pull/355))
- Changed the trait `DekuWrite` to `DekuWriter`
- The more internal (with context) `write(..)` was replaced with `to_writer(..)`.
With the switch to internal streaming, the variables `deku::output` are now not possible and were removed. `deku::writer` is a replacement for some of the functionality.

Old:
```rust
fn bit_flipper_write(
    field_a: u8,
    field_b: u8,
    output: &mut BitVec<u8, Msb0>,
    bit_size: BitSize,
) -> Result<(), DekuError> {
    // Access to previously written fields
    println!("field_a = 0x{:X}", field_a);

    // value of field_b
    println!("field_b = 0x{:X}", field_b);

    // Size of the current field
    println!("bit_size: {:?}", bit_size);

    // flip the bits on value if field_a is 0x01
    let value = if field_a == 0x01 { !field_b } else { field_b };

    value.write(output, bit_size)
}

#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
struct DekuTest {
    field_a: u8,

    #[deku(
        writer = "bit_flipper_write(*field_a, *field_b, deku::output, BitSize(8))"
    )]
    field_b: u8,
}
````

New:
```rust
fn bit_flipper_write<W: Write>(
    field_a: u8,
    field_b: u8,
    writer: &mut Writer<W>,
    bit_size: BitSize,
) -> Result<(), DekuError> {
    // Access to previously written fields
    println!("field_a = 0x{:X}", field_a);

    // value of field_b
    println!("field_b = 0x{:X}", field_b);

    // Size of the current field
    println!("bit_size: {:?}", bit_size);

    // flip the bits on value if field_a is 0x01
    let value = if field_a == 0x01 { !field_b } else { field_b };

    value.to_writer(writer, bit_size)
}

#[derive(Debug, PartialEq, DekuRead, DekuWrite)]
struct DekuTest {
    field_a: u8,

    #[deku(
        writer = "bit_flipper_write(*field_a, *field_b, deku::writer, BitSize(8))"
    )]
    field_b: u8,
}
```
- Added `DekuError::Write` to denote `io::Write` errors

## Bug fix
- Fix error for invalid deku_id generation on generic enum ([#411](https://github.com/sharksforarms/deku/pull/411))

## [0.16.0] - 2023-02-28

### Changes
- Faster build times: Optimize derive macros ([@dullbananas](https://github.com/dullbananas)) ([#320](https://github.com/sharksforarms/deku/pull/320))
- Support for multiple arguments in enum `id` ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#315](https://github.com/sharksforarms/deku/pull/315))

### Bug fix
- Fixes [#264](https://github.com/sharksforarms/deku/issues/264) reported by [wildbook](https://github.com/wildbook): Drop MaybeUninit when failing to read entire slice ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#317](https://github.com/sharksforarms/deku/pull/317))

## [0.15.1] - 2022-12-19

Small bug fix: Use fully qualified path when calling `write` as it may clash with other impls

## [0.15.0] - 2022-11-16

### Breaking/Performance

- Upgrade to bitvec 1.0.0 may cause some breaking changes in some code bases.
- Performance note: Upgrade to bitvec 1.0.0 has shown negative performance impacts.

### Changes

- Upgrade to bitvec 1.0.0 ([@JuanPotato](https://github.com/JuanPotato) & [@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#281](https://github.com/sharksforarms/deku/pull/281))
- impl From<DekuError> for std::io::Error ([@caass](https://github.com/caass)) ([#285](https://github.com/sharksforarms/deku/pull/285))
- Fix typo in docs ([@vidhanio](https://github.com/vidhanio)) ([#291](https://github.com/sharksforarms/deku/pull/291))

### Bug fix

- Fix regression with unaligned u8 ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#294](https://github.com/sharksforarms/deku/pull/294))

## [0.14.1] - 2022-10-09

### Bug fix

- Fix issue where endianness trickery wouldn't swap bytes correctly when reading less than the full amount into an integer ([@caass](https://github.com/caass)) ([#283](https://github.com/sharksforarms/deku/pull/283))

### Changed

- Constify primitive bit size of types ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#279](https://github.com/sharksforarms/deku/pull/279))

## [0.14.0] - 2022-10-06

This release introduces a performance specialization/optimization in the read path for bytes

### Breaking
- `Size` enum removed in favor of `BitSize` and `ByteSize`, this change is to allow a performance optimization in the byte reading
- Byte specialization ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#278](https://github.com/sharksforarms/deku/pull/278))

### Added
- Add logging feature ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#271](https://github.com/sharksforarms/deku/pull/271))

## [0.13.1] - 2022-06-09

-  Documentation fix for `Size::byte_size` ([@korrat](https://github.com/korrat)) ([#261](https://github.com/sharksforarms/deku/pull/261))
-  Derive `Clone` on `DekuError` ([@interruptinuse](https://github.com/interruptinuse)) ([#255](https://github.com/sharksforarms/deku/pull/255))

# 🚨 NOTICE 🚨

- Fixed undefined behavior in the use of `MaybeUninit` in slice implementation ([#254](https://github.com/sharksforarms/deku/pull/254))
- Backported fix to 0.12 series as 0.12.6 and yanked affected versions (0.13.0, 0.12.5, 0.12.4)

## [0.13.0] - 2022-02-26

- Fixed no_std example/tests ([@korrat](https://github.com/korrat)) ([#247](https://github.com/sharksforarms/deku/pull/247))

### Breaking
- Sign extend integers ([@korrat](https://github.com/korrat)) ([#238](https://github.com/sharksforarms/deku/pull/238))

## [0.12.6] - 2022-06-09
- (Backport) Fixed undefined behavior in the use of `MaybeUninit` in slice implementation ([#254](https://github.com/sharksforarms/deku/pull/254))

## [0.12.5] - 2021-11-11
- Show struct ident in assertion error message ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#239](https://github.com/sharksforarms/deku/pull/239))

## [0.12.4] - 2021-10-11
- Add Read/Write impls for generic arrays ([@xlambein](https://github.com/xlambein)) ([#235](https://github.com/sharksforarms/deku/pull/235))

## [0.12.3] - 2021-07-06
- Bug fix for structs/enums which also define a `to_bytes` function

## [0.12.2] - 2021-06-15
- Bug fix for in primitive bitslice convertion ([issue](https://github.com/sharksforarms/deku/issues/224)/[commit](https://github.com/sharksforarms/deku/commit/8d58bc6c65a9f3305d22ebe1bb5a685c39295863))
- Added Miri tests including testing on big endian target ([#211](https://github.com/sharksforarms/deku/pull/211))

## [0.12.1] - 2021-05-25
- Add support for raw indentifiers ([@Visse](https://github.com/visse)) ([#221](https://github.com/sharksforarms/deku/pull/221))
- Dependency updates

## [0.12.0] - 2021-04-13

### Breaking
- `const_generics` feature enabled by default

### Added
- Add optional `const_generics` feature ([@soruh](https://github.com/soruh)) ([#187](https://github.com/sharksforarms/deku/pull/187))
    - This allows for reading/writing arrays with >32 elements when enabled
- DekuRead+DekuWrite implementations for Cow<T> ([@abungay](https://github.com/abungay)) ([#186](https://github.com/sharksforarms/deku/pull/186))
- DekuRead+DekuWrite implementations for HashMap ([@abungay](https://github.com/abungay)) ([#199](https://github.com/sharksforarms/deku/pull/199))
- DekuRead+DekuWrite implementations for HashSet ([@abungay](https://github.com/abungay)) ([#199](https://github.com/sharksforarms/deku/pull/199))
- DekuWrite implementations for &T ([@abungay](https://github.com/abungay)) ([#199](https://github.com/sharksforarms/deku/pull/199))
- DekuRead+DekuWrite implementations for tuple ([@abungay](https://github.com/abungay)) ([#198](https://github.com/sharksforarms/deku/pull/198))

### Other
- Updated dependencies
- Updated wasm example
- Fix: Parenthesize pad/update attributes ([@wcampbell0x2a](https://github.com/wcampbell0x2a)) ([#195](https://github.com/sharksforarms/deku/pull/195))
- Fixed failing code coverage ([@abungay](https://github.com/abungay)) ([#200](https://github.com/sharksforarms/deku/pull/200))
- Update DekuRead documentation ([@caass](https://github.com/caass)) ([fcfdc24](https://github.com/sharksforarms/deku/commit/fcfdc24eca1b8663f9a2cd2d0d8ad6534b08a862)/[#196](https://github.com/sharksforarms/deku/pull/196))
- Updated hexlit dependency ([@inspier](https://github.com/inspier)) ([#189](https://github.com/sharksforarms/deku/pull/189))
- Refactoring and code improvements ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.11.0] - 2020-02-25

### Breaking
- Removed `bitvec` from `deku::prelude` ([#181](https://github.com/sharksforarms/deku/pull/181))
    - This will break custom `reader` and `writer` function definitions
    - `bitvec` is re-exported via: `deku::bitvec::` (this contains `bitvec::prelude::*`)

### Added
- Added `DekuEnumExt` to provide extra utility functions to enums. ([#176](https://github.com/sharksforarms/deku/pull/176))
    - This trait is implemented on enums derived with `#[derive(DekuRead)]`
    - This trait currently contains 1 function: `deku_id()`
    - `deku_id` can be called on an enum variant to get the deku `id` of the variant
- Added `Incomplete(NeedSize)` variant on `DekuError` ([#177](https://github.com/sharksforarms/deku/pull/177))
- Added `CODE_OF_CONDUCT.md`
- Code improvements ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.10.1] - 2020-02-25

- Update bitvec dependency to fix [build failures](https://github.com/bitvecto-rs/bitvec/issues/105)

## [0.10.0] - 2020-01-09
### Breaking
- Enum's which don't specify an `id` attribute now default to their discriminant value
instead of being treated as a catch-all ([#139](https://github.com/sharksforarms/deku/pull/139))
- Removed `BitSize` in favor of a new enum `Size` with two variants, `Bits` and `Bytes` ([#138](https://github.com/sharksforarms/deku/pull/138))
- Added namespacing to internal variables. `deku::` is used to access internal variables in token fields. ([#150](https://github.com/sharksforarms/deku/pull/150))
For example, `reader = "my_reader(deku::rest, deku::bit_offset)"` or `writer = "my_writer(deku::output)"`
- Introduced a lifetime to `DekuRead` in support of zero-copy reading ([#158](https://github.com/sharksforarms/deku/pull/158))

### Added
- Zero-copy reading on &[u8] ([#158](https://github.com/sharksforarms/deku/pull/158))
- Padding related attributes: `pad_bits_before`, `pad_bytes_before`, `pad_bits_after`, `pad_bytes_after` ([#163](https://github.com/sharksforarms/deku/pull/163))
- Assertion related attributes: `assert`, `assert_eq` ([#164](https://github.com/sharksforarms/deku/pull/164))
- Ability to use more types in enum's `type` attribute ([#162](https://github.com/sharksforarms/deku/pull/162))
- Ability to use LitByteStr in enum's `id` attribute, for example `id = b"0x01"` ([#162](https://github.com/sharksforarms/deku/pull/162))
- Access to read offset via bit_offset and byte_offset internal variables. ([#149](https://github.com/sharksforarms/deku/pull/149))
These are accessed via `deku::` namespace, `deku::bit_offset` and `deku::byte_offset`. ([#150](https://github.com/sharksforarms/deku/pull/150))
- `#[deku(temp)]` attribute, enabled via `deku_derive` proc-macro attribute. ([#136](https://github.com/sharksforarms/deku/pull/136))
This allows reading/use of a field without it being stored in the container.
- DekuRead+DekuWrite implementations for CString ([#144](https://github.com/sharksforarms/deku/pull/144))
- DekuRead+DekuWrite implementations for NonZeroT types ([#140](https://github.com/sharksforarms/deku/pull/140))
- DekuRead+DekuWrite implementations for bool ([#161](https://github.com/sharksforarms/deku/pull/161))
- DekuRead+DekuWrite implementations for () ([#159](https://github.com/sharksforarms/deku/pull/159))
- DekuRead+DekuWrite implementations for Box<T> and Box<[T]> ([#160](https://github.com/sharksforarms/deku/pull/160))

### Other
- Internal code/test refactoring
- Code improvements ([@myrrlyn](https://github.com/myrrlyn), [@wcampbell0x2a](https://github.com/wcampbell0x2a), [@inspier](https://github.com/inspier))

## [0.9.3] - 2020-12-14
- Patch release to fix semver break in darling,
[this has since been fixed](https://github.com/TedDriggs/darling/issues/107)

## [0.9.2 - yanked] - 2020-12-14
- Patch release to fix semver break in darling,
[this has since been fixed](https://github.com/TedDriggs/darling/issues/107)

## [0.9.1] - 2020-10-31
- Changed minimum bitvec version to 0.19.4 to have desired `offset_from`
functionality (https://github.com/myrrlyn/bitvec/issues/86). This was missed in
0.9.0 release.
- Code improvements ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.9.0] - 2020-10-30

- Added `magic` attribute, this allows the ability to specify a set of bytes
which must be present at the start of the data
([@samuelsleight](https://github.com/samuelsleight))
- Added `until` attribute, this allows the ability to read until a given predicate
([@samuelsleight](https://github.com/samuelsleight))
- Added `bits_read` and `bytes_read` container attributes, this allows the ability to specify
an amount of bits/bytes to read inside a Vec<T>
([@samuelsleight](https://github.com/samuelsleight))
- Improved documentation
- Refactored test cases
- Code improvements ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.8.0] - 2020-09-29

- `write` now takes a `&mut BitVec` instead of returning a BitVec, this optimization
speeds up serialization ([@agausmann](https://github.com/agausmann))

The following items have been renamed: ([@wcampbell0x2a](https://github.com/wcampbell0x2a))
- Renamed `id_type` in favor of `type`
- Renamed `id_bits` in favor of `bits`
- Renamed `id_bytes` in favor of `bytes`

Internal:
- Updated criterion to latest
- Using tarpaulin for code coverage now
- Swapped hex! macro ([@inspier](https://github.com/inspier))
- Code improvements ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.7.2] - 2020-09-02

- Added `ctx_default` attribute, this allows the ability to specify defaults to
types accepting a `ctx` if none are provided
- Updated documentation regarding the concept of context and how it
applies to some attributes
- Added validation to `id` attribute
- `endian` attribute now accepts an expression (still accepts `big` or `little`)
- Updated bitvec dependency

## [0.7.1] - 2020-07-31

- Added `id` attribute to top-level enums which allows to specify the enum id,
for example a value coming via a context variable

## [0.7.0] - 2020-07-28

- Added `cond` attribute which allows for conditional parsing or skipping of a field
- Added `id_pat` attribute which allows pattern matching for enum variants

Community:

- Added `ctx` attribute which adds the ability to pass context to child parsers from the parent ([@constfold](https://github.com/constfold))
- Internal refactoring of `endian`, `bits` and `count` attributes, they are now sugar around the `ctx` ([@constfold](https://github.com/constfold))
- Renamed `to_bitvec` to `to_bits` ([@wcampbell0x2a](https://github.com/wcampbell0x2a))

## [0.6.1] - 2020-07-06

- Enum variant specified without an `id` attribute is now considered the catch-all

## [0.6.0] - 2020-06-22

- Added `DekuContainerRead` and `DekuContainerWrite` to expose `from_bytes`, `to_bytes` and `to_bitvec`
- Added `release.toml`
- Added `CHANGELOG.md` to track changes

[Unreleased]: https://github.com/sharksforarms/deku/compare/deku-v0.19.0...HEAD

[0.19.1]: https://github.com/sharksforarms/deku/compare/deku-v0.19.0...deku-v0.19.1

[0.19.0]: https://github.com/sharksforarms/deku/compare/deku-v0.18.1...deku-v0.19.0

[0.18.1]: https://github.com/sharksforarms/deku/compare/deku-v0.18.0...deku-v0.18.1

[0.18.0]: https://github.com/sharksforarms/deku/compare/deku-v0.17.0...deku-v0.18.0

[0.17.0]: https://github.com/sharksforarms/deku/compare/deku-v0.16.0...deku-v0.17.0

[0.16.0]: https://github.com/sharksforarms/deku/compare/deku-v0.15.1...deku-v0.16.0

[0.15.1]: https://github.com/sharksforarms/deku/compare/deku-v0.15.0...deku-v0.15.1

[0.15.0]: https://github.com/sharksforarms/deku/compare/deku-v0.14.1...deku-v0.15.0

[0.14.1]: https://github.com/sharksforarms/deku/compare/deku-v0.14.0...deku-v0.14.1

[0.14.0]: https://github.com/sharksforarms/deku/compare/deku-v0.13.1...deku-v0.14.0

[0.13.1]: https://github.com/sharksforarms/deku/compare/deku-v0.13.0...deku-v0.13.1

[0.13.0]: https://github.com/sharksforarms/deku/compare/deku-v0.12.6...deku-v0.13.0

[0.12.6]: https://github.com/sharksforarms/deku/compare/deku-v0.12.5...deku-v0.12.6

[0.12.5]: https://github.com/sharksforarms/deku/compare/deku-v0.12.4...deku-v0.12.5

[0.12.4]: https://github.com/sharksforarms/deku/compare/deku-v0.12.3...deku-v0.12.4

[0.12.3]: https://github.com/sharksforarms/deku/compare/deku-v0.12.2...deku-v0.12.3

[0.12.2]: https://github.com/sharksforarms/deku/compare/deku-v0.12.1...deku-v0.12.2

[0.12.1]: https://github.com/sharksforarms/deku/compare/deku-v0.12.0...deku-v0.12.1

[0.12.0]: https://github.com/sharksforarms/deku/compare/deku-v0.11.0...deku-v0.12.0

[0.11.0]: https://github.com/sharksforarms/deku/compare/deku-v0.10.1...deku-v0.11.0

[0.10.1]: https://github.com/sharksforarms/deku/compare/deku-v0.10.0...deku-v0.10.1

[0.10.0]: https://github.com/sharksforarms/deku/compare/deku-v0.9.3...deku-v0.10.0

[0.9.3]: https://github.com/sharksforarms/deku/compare/deku-v0.9.1...deku-v0.9.3

[0.9.2]: https://github.com/sharksforarms/deku/compare/deku-v0.9.1...deku-v0.9.2

[0.9.1]: https://github.com/sharksforarms/deku/compare/deku-v0.9.0...deku-v0.9.1

[0.9.0]: https://github.com/sharksforarms/deku/compare/deku-v0.8.0...deku-v0.9.0

[0.8.0]: https://github.com/sharksforarms/deku/compare/deku-v0.7.2...deku-v0.8.0

[0.7.2]: https://github.com/sharksforarms/deku/compare/deku-v0.7.1...deku-v0.7.2

[0.7.1]: https://github.com/sharksforarms/deku/compare/deku-v0.7.0...deku-v0.7.1

[0.7.0]: https://github.com/sharksforarms/deku/compare/deku-v0.6.1...deku-v0.7.0

[0.6.1]: https://github.com/sharksforarms/deku/compare/deku-v0.6.0...deku-v0.6.1
