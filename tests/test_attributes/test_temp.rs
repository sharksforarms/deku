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
fn test_temp_value_assert_eq() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(endian = "big")]
    struct TestStruct {
        #[deku(temp, temp_value = "Self::SIZE", assert_eq = "Self::SIZE")]
        size: u16,
        // `size` stays in scope for the fields after it
        #[deku(assert = "u16::from(*data) < *size")]
        data: u8,
    }

    impl TestStruct {
        const SIZE: u16 = 128;
    }

    let test_data: Vec<u8> = [0x00, 0x80, 0x01].to_vec();

    let ret_read = TestStruct::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestStruct { data: 0x01 }, ret_read);

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data, ret_write);

    let ret_read = TestStruct::try_from([0x00, 0x81, 0x01].as_slice());
    assert!(matches!(ret_read, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_assert_checked_on_write() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct {
        #[deku(temp, temp_value = "data.len() as u8", assert = "*size <= 2")]
        size: u8,
        #[deku(count = "size")]
        data: Vec<u8>,
    }

    let test_data: Vec<u8> = [0x01, 0x02].to_vec();

    let ret_read = TestStruct::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestStruct { data: vec![0x02] }, ret_read);

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data, ret_write);

    let ret_write = TestStruct { data: vec![0; 3] }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_skipped_on_write() {
    #[deku_derive(DekuWrite)]
    struct TestStruct {
        #[deku(temp, skip, temp_value = "data[0]")]
        first: u8,
        #[deku(temp, skip(write), temp_value = "data[1]")]
        second: u8,
        data: Vec<u8>,
    }

    assert!(TestStruct { data: vec![] }.to_bytes().unwrap().is_empty());
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_guard_on_earlier_field() {
    #[deku_derive(DekuRead, DekuWrite)]
    struct TestStruct {
        #[deku(assert = "*divisor != 0")]
        divisor: u8,
        #[deku(temp, temp_value = "10 / *divisor", assert = "*quotient <= 5")]
        quotient: u8,
    }

    let ret_read = TestStruct::try_from([0, 0].as_slice());
    assert!(matches!(ret_read, Err(DekuError::Assertion(_))));
    let ret_write = TestStruct { divisor: 0 }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
    assert_eq!(TestStruct { divisor: 2 }.to_bytes().unwrap(), vec![2, 5]);
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_before_independent_assert() {
    fn quotient(divisor: u8) -> Result<u8, DekuError> {
        10u8.checked_div(divisor)
            .ok_or_else(|| DekuError::InvalidParam("zero divisor".into()))
    }

    #[deku_derive(DekuWrite)]
    struct TestStruct {
        divisor: u8,
        #[deku(temp, temp_value = "quotient(*divisor)?", assert = "*divisor > 1")]
        result: u8,
    }

    let ret_write = TestStruct { divisor: 0 }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::InvalidParam(_))));
    let ret_write = TestStruct { divisor: 1 }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_skipped_temp_assert_and_later_use() {
    #[deku_derive(DekuWrite)]
    struct TestStruct {
        #[deku(temp, skip, temp_value = "*data", assert = "(1..=3).contains(size)")]
        size: u8,
        #[deku(assert = "*data == *size")]
        data: u8,
    }

    assert_eq!(TestStruct { data: 2 }.to_bytes().unwrap(), vec![2]);
    let ret_write = TestStruct { data: 4 }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_skipped_with_assertion() {
    #[deku_derive(DekuWrite)]
    struct TestStruct {
        #[deku(temp, skip(write), temp_value = "*data", assert_eq = "1")]
        size: u8,
        #[deku(assert_eq = "*size")]
        data: u8,
    }

    assert_eq!(TestStruct { data: 1 }.to_bytes().unwrap(), vec![1]);
    let ret_write = TestStruct { data: 2 }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_assert_eq_checked_on_write() {
    #[deku_derive(DekuWrite)]
    struct TestStruct {
        #[deku(temp, temp_value = "data.len() as u8", assert_eq = "2")]
        size: u8,
        data: Vec<u8>,
    }

    let ret_write = TestStruct { data: vec![0] }.to_bytes();
    assert!(matches!(ret_write, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_assert_eq_without_temp_value() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    struct TestStruct(#[deku(temp, assert_eq = "0x01")] u8, u8);

    let ret_read = TestStruct::try_from([0x01, 0x02].as_slice()).unwrap();
    assert_eq!(TestStruct(0x02), ret_read);

    // nothing is written for the temp field, so there is nothing to assert
    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(vec![0x02], ret_write);

    let ret_read = TestStruct::try_from([0x03, 0x02].as_slice());
    assert!(matches!(ret_read, Err(DekuError::Assertion(_))));
}

#[test]
#[cfg(feature = "alloc")]
fn test_temp_value_assert_eq_enum() {
    #[deku_derive(DekuRead, DekuWrite)]
    #[derive(PartialEq, Debug)]
    #[deku(id_type = "u8")]
    enum TestEnum {
        #[deku(id = "0xAB")]
        VarA(
            #[deku(temp, temp_value = "0x01", assert_eq = "0x01")] u8,
            u8,
        ),
    }

    let test_data: Vec<u8> = [0xab, 0x01, 0x02].to_vec();

    let ret_read = TestEnum::try_from(test_data.as_slice()).unwrap();
    assert_eq!(TestEnum::VarA(0x02), ret_read);

    let ret_write: Vec<u8> = ret_read.try_into().unwrap();
    assert_eq!(test_data, ret_write);
}
