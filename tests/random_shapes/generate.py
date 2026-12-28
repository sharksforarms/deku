"""Writes a Rust program that checks random deku types.

usage: generate.py SEED COUNT OUTPUT

Each shape is a pair of types with the same attributes. `Fast` can use the
batched reads and writes. `Slow` cannot, because each of its fields has
`seek_from_current = "0"`, and its enum id has a width given as an expression.
The same seed and index always give the same shape.
"""

import random
import sys

UNSIGNED = {"u8": 8, "u16": 16, "u32": 32, "u64": 64, "u128": 128}
SIGNED = {"i8": 8, "i16": 16, "i32": 32, "i64": 64, "i128": 128}
FLOATS = {"f32": 32, "f64": 64}
PADDING_BITS = [0, 1, 2, 3, 5, 7, 8, 9, 13, 17]
DERIVE = "#[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite)]"
DERIVE_BIT_FIELD = "#[derive(Debug, Clone, PartialEq, DekuRead, DekuWrite, DekuBitField)]"
NO_BATCH = 'seek_from_current = "0"'


def attribute(parts):
    return f"#[deku({', '.join(parts)})] " if parts else ""


class Field:
    """One field: its attributes, its type, and the code that makes a value."""

    def __init__(self, attrs, ty, make, number=None):
        self.attrs = attrs
        self.ty = ty
        self.make = make
        # The type if a later field can use this one as a number.
        self.number = number


class Shape:
    def __init__(self, seed, index):
        self.random = random.Random(f"{seed}/{index}")
        self.name = f"s{seed}_{index}"
        self.children = []
        # False if a value that was read need not read back after a write.
        self.round_trips = True
        self.max_bytes = 0

    def chance(self, probability):
        return self.random.random() < probability

    def width(self, bits):
        """A field width of at most `bits`, often a small or a full one."""
        if bits <= 8:
            return self.random.randint(1, bits)
        choices = [1, 2, 3, 4, 5, 7, 8, bits]
        return self.random.choice(choices + [self.random.randint(1, bits)] * 2)

    @staticmethod
    def value(ty, bits):
        if ty in UNSIGNED:
            return f"random.unsigned({bits}) as {ty}"
        if ty in SIGNED:
            return f"random.signed({bits}) as {ty}"
        if ty in FLOATS:
            return f"random.signed(20) as {ty}"
        return "random.bool()"

    @staticmethod
    def parent_context(endian, order):
        """The `ctx` that a parent with these attributes passes to a child."""
        params = (["_endian: Endian"] if endian else []) + (["_order: Order"] if order else [])
        return [f'ctx = "{", ".join(params)}"'] if params else []

    def child_name(self):
        return f"Child{len(self.children)}"

    def bit_field(self, endian, order):
        name = self.child_name()
        top = ['endian = "big"'] + self.parent_context(endian, order)
        if order:
            top.append('bit_order = "msb"')
        if self.chance(0.5):
            return self.bit_field_struct(name, top)
        return self.bit_field_enum(name, top)

    def bit_field_struct(self, name, top):
        fields, makes = [], []
        total = left = self.random.randint(1, 64)
        while left > 0:
            ty = self.random.choice(["u8", "u16", "u32", "u64", "bool"])
            bits = min(left, 1 if ty == "bool" else self.width(UNSIGNED[ty]))
            left -= bits
            fields.append(f"#[deku(bits = {bits})] {ty}")
            makes.append(self.value(ty, bits))
        self.children.append(
            f"{DERIVE_BIT_FIELD}\n{attribute(top)}\npub struct {name}({', '.join(fields)});"
        )
        return name, f"{name}({', '.join(makes)})", total

    def bit_field_enum(self, name, top):
        bits = self.random.randint(1, 8)
        count = self.random.randint(1, min(4, 2**bits))
        ids = self.random.sample(range(2**bits), count)
        top = ['id_type = "u8"', f"bits = {bits}"] + top
        variants = ", ".join(f"#[deku(id = {id})] V{i}" for i, id in enumerate(ids))
        self.children.append(
            f"{DERIVE_BIT_FIELD}\n{attribute(top)}\npub enum {name} {{ {variants} }}"
        )
        arms = "".join(f"{i} => {name}::V{i}, " for i in range(1, count))
        return name, f"match random.below({count}) {{ {arms}_ => {name}::V0 }}", bits

    def nested(self, endian, order):
        name = self.child_name()
        # Keeps the place in the list, as the child can add children of its own.
        self.children.append("")
        place = len(self.children) - 1
        fast, _, make = self.container(name, "", self.parent_context(endian, order), nested=True)
        self.children[place] = fast
        return name, make.replace("Self", name)

    def base_field(self, attrs, earlier, endian, order, last, nested):
        """A field without the attributes that any field can have, and its bits."""
        kind = self.random.random()
        if kind < 0.58:
            ty = self.random.choice(["u8", "u8", "u16", "u16", "u32", "u64", "u128"])
            bits = UNSIGNED[ty]
            if self.chance(0.7):
                bits = self.width(bits)
                attrs.append(f"bits = {bits}" if self.chance(0.95) else f'bits = "{bits}"')
            elif order is None and self.chance(0.1):
                bits = 8 * self.random.randint(1, bits // 8)
                attrs.append(f"bytes = {bits // 8}")
            return Field(attrs, ty, self.value(ty, bits), ty), bits
        if kind < 0.68:
            ty = self.random.choice(list(SIGNED))
            bits = SIGNED[ty]
            if self.chance(0.5):
                bits = self.width(bits)
                attrs.append(f"bits = {bits}")
            return Field(attrs, ty, self.value(ty, bits), ty), bits
        if kind < 0.76:
            bits = 8
            if self.chance(0.85):
                bits = self.random.choice([1, 1, 1, 2, 5, 8])
                attrs.append(f"bits = {bits}")
            return Field(attrs, "bool", "random.bool()"), bits
        if kind < 0.79:
            ty = self.random.choice(list(FLOATS))
            return Field(attrs, ty, self.value(ty, 0)), FLOATS[ty]
        if kind < 0.85:
            ty = self.random.choice(["u8", "u8", "u8", "u16", "u32", "i16"])
            count = self.random.randint(0, 5)
            bits = (UNSIGNED | SIGNED)[ty]
            if self.chance(0.25):
                bits = self.width(bits)
                attrs.append(f"bits = {bits}")
            make = f"core::array::from_fn(|_| {self.value(ty, bits)})"
            return Field(attrs, f"[{ty}; {count}]", make), count * bits
        if kind < 0.90 and not nested:
            return Field(attrs, *self.nested(endian, order)), 100
        if kind < 0.95:
            ty, make, bits = self.bit_field(endian, order)
            attrs.append("bit_field")
            return Field(attrs, ty, make), bits
        return self.vec_field(attrs, earlier, last and not nested)

    def vec_field(self, attrs, earlier, can_read_all):
        ty = self.random.choice(["u8", "u8", "u16", "u32", "u64", "bool"])
        bits = UNSIGNED.get(ty, 8)
        if self.chance(0.35):
            bits = 1 if ty == "bool" else self.width(bits)
            attrs.append(f"bits = {bits}")
        counts = [name for name, number in earlier if number in UNSIGNED]
        length = "random.below(5)"
        if can_read_all and self.chance(0.3):
            attrs.append("read_all")
            # The padding of the last byte can read as more elements.
            self.round_trips = False
        elif counts and self.chance(0.6):
            attrs.append(f'count = "(*{self.random.choice(counts)} % 5) as usize"')
        else:
            length = self.random.randint(0, 5)
            attrs.append(f'count = "{length}"')
        make = f"(0..{length}).map(|_| {self.value(ty, bits)}).collect()"
        return Field(attrs, f"Vec<{ty}>", make), 5 * bits

    def field(self, name, earlier, endian, order, last, nested, can_update):
        attrs = []
        if self.chance(0.12):
            endian = self.random.choice(["big", "little"])
            attrs.append(f'endian = "{endian}"')
        if self.chance(0.1):
            order = self.random.choice(["msb", "lsb"])
            attrs.append(f'bit_order = "{order}"')
        field, bits = self.base_field(attrs, earlier, endian, order, last, nested)

        numbers = [name for name, number in earlier if number]
        if numbers and "bit_field" not in attrs and self.chance(0.12):
            parity = self.random.randint(0, 1)
            attrs.append(f'cond = "*{self.random.choice(numbers)} & 1 == {parity}"')
            field.ty = f"Option<{field.ty}>"
            field.make = f"if random.bool() {{ Some({field.make}) }} else {{ None }}"
            field.number = None
        for side in ("before", "after"):
            if self.chance(0.12):
                attrs.append(f'pad_bits_{side} = "{self.random.choice(PADDING_BITS)}"')
            elif self.chance(0.03):
                attrs.append(f'pad_bytes_{side} = "{self.random.randint(0, 3)}"')
        if field.number and self.chance(0.1):
            checks = [f"*{name} != 1", f"*{name} % 2 == 0", f"*{name} < 100"]
            assertion = self.random.choice([f'assert = "{check}"' for check in checks] + ['assert_eq = "0"'])
            attrs.append(assertion)
        if self.chance(0.03):
            attrs.append('magic = b"\\x5a"')
        if can_update and self.chance(0.02):
            attrs.append(f'update = "self.{name}.clone()"')
        if self.chance(0.015):
            seeks = [
                f'seek_from_current = "{self.random.randint(1, 3)}"',
                f'seek_from_start = "{self.random.randint(0, 6)}"',
                "seek_rewind",
            ]
            attrs.append(self.random.choice(seeks))
            # A later field can write over an earlier one.
            self.round_trips = False
        self.max_bytes += bits // 8 + 3
        self.random.shuffle(attrs)
        return field

    def fields(self, count, endian, order, nested=False, variant=False, id_field=None):
        """The fields of the fast type and of the slow one, and the values."""
        named = self.chance(0.6)
        fast, slow, makes, earlier = [], [], [], []
        total = count + (id_field is not None)
        for i in range(total):
            name = f"f{i}" if named else f"field_{i}"
            stores_id = id_field is not None and i == 0
            if stores_id:
                field = id_field
            else:
                can_update = named and not nested and not variant
                last = i == total - 1
                field = self.field(name, earlier, endian, order, last, nested, can_update)
            declaration = ("" if variant else "pub ") + (f"{name}: " if named else "") + field.ty
            has_seek = any(attr.startswith("seek") for attr in field.attrs)
            slow_attrs = field.attrs if stores_id or has_seek else [NO_BATCH] + field.attrs
            fast.append(f"    {attribute(field.attrs)}{declaration}")
            slow.append(f"    {attribute(slow_attrs)}{declaration}")
            makes.append((f"{name}: " if named else "") + field.make)
            earlier.append((name, field.number))
        start, end = "{}" if named else "()"
        bodies = [f"{start}\n" + ",\n".join(lines) + f"\n{end}" for lines in (fast, slow)]
        return *bodies, f"{start} {', '.join(makes)} {end}", named

    def container(self, fast_name, slow_name, ctx, nested=False):
        endian = self.random.choice([None, "big", "big", "big", "little", "little"])
        order = self.random.choice([None, None, "msb", "lsb", "lsb"])
        top = list(ctx)
        if not nested and self.chance(0.15):
            endian, order = self.run_time_orders(top, endian, order)
        if endian:
            top.append(f'endian = "{endian}"')
        if order:
            top.append(f'bit_order = "{order}"')
        elif any("Order" in param for param in ctx):
            # deku passes a `ctx` of type `Order` on to the fields.
            order = "ctx"
        if self.chance(0.03):
            top.append('magic = b"\\x01\\x02"')
        if self.chance(0.65):
            count = self.random.randint(1, 4) if nested else self.random.randint(2, 11)
            fast, slow, make, named = self.fields(count, endian, order, nested)
            end = "" if named else ";"
            head = f"{DERIVE}\n{attribute(top)}\npub struct"
            return f"{head} {fast_name} {fast}{end}", f"{head} {slow_name} {slow}{end}", f"Self {make}"
        return self.enum(fast_name, slow_name, top, endian, order)

    def run_time_orders(self, top, endian, order):
        params, defaults = [], []
        if self.chance(0.7):
            endian = "endian"
            params.append("endian: Endian")
            defaults.append(self.random.choice(["Endian::Big", "Endian::Little"]))
        if not params or self.chance(0.4):
            order = "order"
            params.append("order: Order")
            defaults.append(self.random.choice(["Order::Msb0", "Order::Lsb0"]))
        top += [f'ctx = "{", ".join(params)}"', f'ctx_default = "{", ".join(defaults)}"']
        return endian, order

    def enum(self, fast_name, slow_name, top, endian, order):
        id_type = self.random.choice(["u8", "u8", "u8", "u16", "u32", "u64", "i8"])
        bits = (UNSIGNED | SIGNED)[id_type]
        self.max_bytes += bits // 8
        top = top + [f'id_type = "{id_type}"']
        if self.chance(0.12):
            top.append(f'id_endian = "{self.random.choice(["big", "little"])}"')
        slow_top = list(top)
        if self.chance(0.7):
            bits = self.width(bits)
            top.append(f"bits = {bits}")
            slow_top.append(f'bits = "{bits} + 0"')
        # Positive ids that fit, few enough to choose from.
        ids = 2 ** min(bits - (id_type in SIGNED), 20)

        fast, slow, makes, used = [], [], [], set()

        def add(attr, id_field):
            count = self.random.randint(0, 3)
            name = f"V{len(fast)}"
            head = f"#[deku({attr})] {name}"
            if count == 0 and id_field is None:
                fast.append(head)
                slow.append(head)
                return f"Self::{name}"
            body = self.fields(count, endian, order, variant=True, id_field=id_field)
            fast.append(f"{head} {body[0]}")
            slow.append(f"{head} {body[1]}")
            return f"Self::{name} {body[2]}"

        for _ in range(self.random.randint(1, 5)):
            id = self.random.randrange(ids)
            if id in used:
                continue
            if self.chance(0.75):
                used.add(id)
                makes.append(add(f"id = {id}" if self.chance(0.7) else f'id = "{id}"', None))
                continue
            end, longest = id, id + self.random.choice([1, 5, 300])
            while end + 1 < min(ids, longest) and end + 1 not in used:
                end += 1
            used.update(range(id, end + 1))
            value = f"({id} + random.below({end - id + 1})) as {id_type}"
            makes.append(add(f'id_pat = "{id}..={end}"', Field([], id_type, value, id_type)))
        if self.chance(0.6):
            free = [id for id in range(min(ids, 400)) if id not in used]
            value = str(self.random.choice(free)) if free else "0"
            make = add('id_pat = "_"', Field([], id_type, value, id_type))
            if free:
                makes.append(make)

        arms = "".join(f"{i} => {make}, " for i, make in enumerate(makes[1:], 1))
        choose = f"match random.below({len(makes)}) {{ {arms}_ => {makes[0]} }}"
        types = [
            f"{DERIVE}\n{attribute(attrs)}\npub enum {name} {{\n" + ",\n".join(variants) + "\n}"
            for attrs, name, variants in ((top, fast_name, fast), (slow_top, slow_name, slow))
        ]
        return *types, choose

    def module(self):
        fast, slow, make = self.container("Fast", "Slow", [])
        lines = [
            f"pub mod {self.name} {{",
            "use deku::ctx::{Endian, Order};",
            "use deku::prelude::*;",
            "use random_shapes::*;",
            *self.children,
            fast,
            slow,
        ]
        for name in ("Fast", "Slow"):
            lines.append(f"impl Random for {name} {{ fn random(random: &mut Rng) -> Self {{ {make} }} }}")
        lines.append(
            "pub fn run(seed: u64, inputs: usize) { check::<Fast, Slow>("
            f'Shape {{ name: "{self.name}", round_trips: {str(self.round_trips).lower()}, '
            f"max_bytes: {min(self.max_bytes, 200)} }}, seed, inputs) }}\n}}"
        )
        return "\n".join(lines)


def main():
    seed, count, output = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    shapes = [Shape(seed, index) for index in range(count)]
    lines = ["#![allow(warnings, clippy::all)]"]
    lines += [shape.module() for shape in shapes]
    lines.append("fn main() {\n    let (seed, inputs) = random_shapes::arguments();")
    lines += [f"    {shape.name}::run(seed, inputs);" for shape in shapes]
    lines.append("}")
    with open(output, "w") as file:
        file.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
