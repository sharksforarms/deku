use core::convert::{TryFrom, TryInto};

use deku::prelude::*;

#[test]
#[cfg(feature = "alloc")]
fn test_temp_field_write() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct {
        #[deku(temp, temp_value = "self.field_b.len() as _")]
        field_a: u8,
        #[deku(count = "field_a")]
        field_b: Vec<u8>,
    }

    let test_data: Vec<u8> = [0x01, 0x02].to_vec();
    let test_struct = TestStruct {
        field_b: vec![0x02],
    };
    let ret_write: Vec<u8> = test_struct.to_bytes().unwrap();

    assert_eq!(test_data, ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_field_value_ignore_on_read() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct {
        #[deku(temp, temp_value = "100")]
        field_a: u8,
        #[deku(count = "field_a")]
        field_b: Vec<u8>,
    }

    let test_data: Vec<u8> = [0x02, 0x02, 0x03].to_vec();

    let ret_read = TestStruct::try_from(test_data.as_slice()).unwrap();
    assert_eq!(
        TestStruct {
            field_b: vec![0x02, 0x03]
        },
        ret_read
    );
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_field() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct {
        #[deku(temp)]
        field_a: u8,
        #[deku(count = "field_a")]
        field_b: Vec<u8>,
    }

    let test_data: Vec<u8> = [0x01, 0x02].to_vec();

    let ret_read = TestStruct::try_from(test_data.as_slice()).unwrap();
    assert_eq!(
        TestStruct {
            field_b: vec![0x02]
        },
        ret_read
    );

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data[1..].to_vec(), ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_field_unnamed() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct(#[deku(temp)] u8, #[deku(count = "field_0")] Vec<u8>);

    let test_data: Vec<u8> = [0x01, 0x02].to_vec();

    let ret_read = TestStruct::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestStruct(vec![0x02]), ret_read);

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data[1..].to_vec(), ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_field_unnamed_write() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct(
        #[deku(temp, temp_value = "self.0.len() as _")] u8,
        #[deku(count = "field_0")] Vec<u8>,
    );

    let test_data: Vec<u8> = [0x01, 0x02].to_vec();
    let test_struct = TestStruct(vec![0x02]);
    let ret_write: Vec<u8> = test_struct.to_bytes().unwrap();

    assert_eq!(test_data, ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_enum_field() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(id_type = "u8")]
    enum TestEnum {
        #[deku(id = "0xAB")]
        VarA {
            #[deku(temp)]
            field_a: u8,
            #[deku(count = "field_a")]
            field_b: Vec<u8>,
        },
    }

    let test_data: Vec<u8> = [0xab, 0x01, 0x02].to_vec();

    let ret_read = TestEnum::try_from(test_data.as_slice()).unwrap();
    assert_eq!(
        TestEnum::VarA {
            field_b: vec![0x02]
        },
        ret_read
    );

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(vec![0xab, 0x02], ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_enum_field_write() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(id_type = "u8")]
    enum TestEnum {
        #[deku(id = "0xAB")]
        VarA {
            #[deku(
                temp,
                temp_value = "if let TestEnum::VarA { field_b } = self { field_b.len() as _ } else { unreachable!() };"
            )]
            field_a: u8,
            #[deku(count = "field_a")]
            field_b: Vec<u8>,
        },
        #[deku(id = "0xBA")]
        VarB(u8),
    }

    let test_data: Vec<u8> = [0xab, 0x01, 0x02].to_vec();
    let ret_write: Vec<u8> = TestEnum::VarA {
        field_b: vec![0x02],
    }
    .to_bytes()
    .unwrap();
    assert_eq!(test_data, ret_write);

    let test_data: Vec<u8> = [0xba, 0x10].to_vec();
    let ret_write: Vec<u8> = TestEnum::VarB(0x10).to_bytes().unwrap();
    assert_eq!(test_data, ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_enum_all_fields_temp() {
    // Removing the temp fields leaves `VarA {}`, which the derived code must
    // not refer to as the bare path `Self::VarA`.
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(id_type = "u8")]
    enum TestEnum {
        #[deku(id = "0xAB")]
        VarA {
            #[deku(temp, temp_value = "0x01")]
            field_a: u8,
        },
        #[deku(id = "0xBA")]
        VarB(u8),
    }

    let test_data: Vec<u8> = [0xab, 0x01].to_vec();

    let ret_read = TestEnum::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestEnum::VarA {}, ret_read);
    assert_eq!(0xab, ret_read.deku_id().unwrap());

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data, ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_enum_all_fields_temp_tuple() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(id_type = "u8")]
    enum TestEnum {
        #[deku(id = "0xAB")]
        VarA(#[deku(temp, temp_value = "0x01")] u8),
        #[deku(id = "0xBA")]
        VarB(u8),
    }

    let test_data: Vec<u8> = [0xab, 0x01].to_vec();

    let ret_read = TestEnum::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestEnum::VarA(), ret_read);
    assert_eq!(0xab, ret_read.deku_id().unwrap());

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data, ret_write);
}

#[test]
#[cfg(feature = "alloc")]
fn test_cfg_attr_deku_derive_struct() {
    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), deku(endian = "big"))]
    #[cfg_attr(any(), deku(magic = b"NOPE"))]
    #[derive(PartialEq, Debug)]
    struct Baz {
        #[cfg_attr(all(), deku(temp, temp_value = "self.payload.len() as u16"))]
        length: u16,
        #[cfg_attr(all(), deku(count = "length"))]
        payload: Vec<u16>,
    }

    let data: Vec<u8> = vec![0x00, 0x02, 0x12, 0x34, 0x56, 0x78];
    let (_rest, val) = Baz::from_bytes((&data, 0)).unwrap();
    assert_eq!(
        val,
        Baz {
            payload: vec![0x1234, 0x5678],
        }
    );
    assert_eq!(val.to_bytes().unwrap(), data);
}

#[test]
#[cfg(feature = "alloc")]
fn test_cfg_attr_deku_derive_disabled_temp_and_mixed_attrs() {
    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), derive(PartialEq, Debug), deku(endian = "big"))]
    struct Mixed {
        #[cfg_attr(any(), deku(temp))]
        kept: u8,
        #[cfg_attr(
            all(),
            cfg_attr(all(), deku(temp, temp_value = "self.items.len() as u8"))
        )]
        len: u8,
        #[cfg_attr(all(), deku(count = "len"))]
        items: Vec<u16>,
    }

    let data: Vec<u8> = vec![0xAA, 0x02, 0x00, 0x01, 0x00, 0x02];
    let (_rest, val) = Mixed::from_bytes((&data, 0)).unwrap();
    assert_eq!(
        val,
        Mixed {
            kept: 0xAA,
            items: vec![1, 2],
        }
    );
    assert_eq!(val.to_bytes().unwrap(), data);
}

#[test]
#[cfg(feature = "alloc")]
fn test_cfg_attr_deku_derive_tuple_and_enum() {
    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), deku(endian = "big"))]
    #[derive(PartialEq, Debug)]
    struct TuplePacket(
        #[cfg_attr(all(), deku(temp, temp_value = "self.0.len() as u8"))] u8,
        #[cfg_attr(all(), deku(count = "field_0"))] Vec<u16>,
    );

    let tuple_bytes: Vec<u8> = vec![0x02, 0x01, 0x02, 0x03, 0x04];
    let (_, tuple_val) = TuplePacket::from_bytes((&tuple_bytes, 0)).unwrap();
    assert_eq!(tuple_val, TuplePacket(vec![0x0102, 0x0304]));
    assert_eq!(tuple_val.to_bytes().unwrap(), tuple_bytes);

    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), deku(id_type = "u8", endian = "big"))]
    #[derive(PartialEq, Debug)]
    enum Packet {
        #[cfg_attr(all(), deku(id = "0x01"))]
        Data {
            #[cfg_attr(all(), deku(temp, temp_value = "bytes.len() as u8"))]
            len: u8,
            #[cfg_attr(all(), deku(count = "len"))]
            bytes: Vec<u8>,
        },
        #[cfg_attr(all(), deku(id = "0x02"))]
        Empty {
            #[cfg_attr(all(), deku(temp, temp_value = "0xFF"))]
            tag: u8,
        },
    }

    let data_bytes: Vec<u8> = vec![0x01, 0x02, 0xAA, 0xBB];
    let (_, pkt) = Packet::from_bytes((&data_bytes, 0)).unwrap();
    assert_eq!(
        pkt,
        Packet::Data {
            bytes: vec![0xAA, 0xBB],
        }
    );
    assert_eq!(pkt.to_bytes().unwrap(), data_bytes);

    let empty_bytes: Vec<u8> = vec![0x02, 0xFF];
    let (_, empty_pkt) = Packet::from_bytes((&empty_bytes, 0)).unwrap();
    assert_eq!(empty_pkt, Packet::Empty {});
    assert_eq!(empty_pkt.to_bytes().unwrap(), empty_bytes);
}

#[test]
#[cfg(feature = "alloc")]
fn test_cfg_attr_deku_derive_generic_and_transparent() {
    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(
        all(),
        deku(
            endian = "big",
            read_bound = "for<'a> T: DekuReader<'a, deku::ctx::Endian>",
            write_bound = "T: DekuWriter<deku::ctx::Endian>"
        )
    )]
    #[repr(transparent)]
    #[derive(PartialEq, Debug)]
    struct Wrapper<T>
    where
        T: core::fmt::Debug,
    {
        #[cfg_attr(all(), deku(temp, temp_value = "self.items.len() as u8"))]
        len: u8,
        #[cfg_attr(all(), deku(count = "len"))]
        items: Vec<T>,
    }

    let data: Vec<u8> = vec![0x02, 0x00, 0x0A, 0x00, 0x14];
    let (_, wrapped) = Wrapper::<u16>::from_bytes((&data, 0)).unwrap();
    assert_eq!(
        wrapped,
        Wrapper {
            items: vec![10, 20]
        }
    );
    assert_eq!(wrapped.to_bytes().unwrap(), data);
}

#[test]
fn test_cfg_attr_deku_derive_disabled_keeps_fields() {
    #[cfg_attr(any(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(any(), deku(endian = "big"))]
    #[derive(PartialEq, Debug)]
    struct DisabledBaz {
        #[cfg_attr(any(), deku(temp))]
        length: u16,
        payload: [u16; 2],
    }

    let val = DisabledBaz {
        length: 2,
        payload: [1, 2],
    };
    assert_eq!(val.length, 2);
    assert_eq!(val.payload, [1, 2]);
}

#[test]
fn test_cfg_attr_deku_derive_enum_cfg_repr_and_multi_temp() {
    #[cfg_attr(all(), deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), repr(u8))]
    #[cfg_attr(all(), deku(id_type = "u8"))]
    #[derive(PartialEq, Debug)]
    enum ReprEnum {
        #[cfg_attr(all(), deku(id = "1"))]
        A {
            #[cfg_attr(any(), deku(temp))]
            #[cfg_attr(all(), deku(temp, temp_value = "0x55"))]
            tag: u8,
            val: u8,
        },
        B = 2,
    }

    let bytes = [0x01, 0x55, 0x99];
    let (_, decoded) = ReprEnum::from_bytes((&bytes, 0)).unwrap();
    assert_eq!(decoded, ReprEnum::A { val: 0x99 });

    let mut out = [0u8; 3];
    let written = decoded.to_slice(&mut out).unwrap();
    assert_eq!(&out[..written], &bytes);

    let (_, decoded_b) = ReprEnum::from_bytes((&[0x02], 0)).unwrap();
    assert_eq!(decoded_b, ReprEnum::B);
    let mut out_b = [0u8; 1];
    let written_b = decoded_b.to_slice(&mut out_b).unwrap();
    assert_eq!(&out_b[..written_b], &[0x02]);
}

mod without_prelude {
    #[cfg_attr(all(), deku::deku_derive(DekuRead, DekuWrite))]
    #[cfg_attr(all(), deku(endian = "big"))]
    #[derive(PartialEq, Debug)]
    struct Qualified {
        #[cfg_attr(all(), deku(temp, temp_value = "0x1234"))]
        magic_num: u16,
        value: u16,
    }

    #[test]
    fn test_cfg_attr_deku_derive_without_prelude() {
        use deku::{DekuContainerRead as _, DekuContainerWrite as _};

        let bytes = [0x12, 0x34, 0x56, 0x78];
        let (_, decoded) = Qualified::from_bytes((&bytes, 0)).unwrap();
        assert_eq!(decoded, Qualified { value: 0x5678 });

        let mut out = [0u8; 4];
        let written = decoded.to_slice(&mut out).unwrap();
        assert_eq!(&out[..written], &bytes);
    }
}
