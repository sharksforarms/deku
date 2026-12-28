# Findings

Found on 2026-12-27 at `2d01b7f1`, with about 5,900 random types. "Since" is the
first pull request with the bug, or `master` if it is older than this stack. #701
fixes 1, and this branch fixes 2 to 5. Bug 6 is still there, because the fix changes
the bytes that existing programs write. The generator reports it as `round-trip`.

| | Bug | Since | Test |
| --- | --- | --- | --- |
| 1 | A `bit_field` before a field with an `assert` does not compile | #701 | `test_bit_field.rs` |
| 2 | A large `count` from the input makes a read panic or abort | `master` | `test_huge_count.rs` |
| 3 | A `Vec<u8>` with a `count` past the end of the input panics | `master` | `test_vec_bytes.rs` |
| 4 | A `Vec<u8>` that starts inside a byte, or that has `bits`, reads wrong values | `master` | `test_vec_bytes.rs` |
| 5 | A `Vec<u8>` with a `count` in a `read_all` list fails on valid input | `master` | `test_vec_bytes.rs` |
| 6 | An `Lsb0` write of whole bytes that starts inside a byte does not read back | `master` | not fixed |

The random types found 1, 3, 4 and 6. Bugs 2 and 5 come from a review of the code
near those findings.

## 1. An assertion after a `bit_field`

```rust
#[deku(endian = "big")]
struct S {
    #[deku(bit_field)]
    kind: Kind,
    #[deku(bits = 4, assert = "*n < 10")]
    n: u8,
}
```

This failed with `cannot find value n in this scope`. The batched read checked the
assertions before it gave the fields their names.

## 2. A large `count`

For a `Vec<u16>` whose `count` is a `u64` field, the input `[0xff; 9]` made the
read panic with `capacity overflow`, also in a release build. The read reserved
memory for the whole `count` before it read an element.

## 3. A `count` past the end

A seek or padding can go past the end of the input. The number of bytes left was
then `end - pos`, which underflows. A debug build panicked. A release build passed
the length check, so a large `count` made it abort.

## 4. A `Vec<u8>` inside a byte

After a field of 4 bits, the input `[0xb5, 0xc7]` gave `[0x75]` for a `Vec<u8>` and
`[0x5c]` for a `[u8; 1]`. The read of a `Vec<u8>` always used `Lsb0`. It also read
whole bytes where the field had `bits = 5`, and the write then failed.

## 5. A `Vec<u8>` in a `read_all` list

To find the end, `read_all` reads one byte ahead. The length check did not count
that byte, so the last element failed with `Incomplete`.

## 6. An `Lsb0` write inside a byte

For little-endian `Lsb0` fields of 1, 8 and 7 bits, the input `[0xb5, 0xc7]` is
written as `[0xda, 0xe3]`. The write of whole bytes does not use the bit order. The
test `a_plain_integer_mid_byte_keeps_its_wire_format` keeps these bytes.
