use std::convert::TryFrom;

use darling::ast::{Data, Fields};
use proc_macro2::TokenStream;
use quote::quote;
#[cfg(feature = "bits")]
use syn::LitStr;

#[cfg(feature = "bits")]
use crate::macros::gen_bit_order_from_str;

use crate::macros::{
    assertion_failed, gen_ctx_types_and_arg, gen_field_args, gen_internal_field_ident,
    gen_struct_destruction, token_contains_string, wrap_default_ctx,
};
use crate::{DekuData, DekuDataEnum, DekuDataStruct, FieldData, Id, from_token};

pub(crate) fn emit_deku_write(input: &DekuData) -> Result<TokenStream, syn::Error> {
    match &input.data {
        Data::Enum(_) => emit_enum(input),
        Data::Struct(_) => emit_struct(input),
    }
}

fn emit_struct(input: &DekuData) -> Result<TokenStream, syn::Error> {
    let crate_ = super::get_crate_name();
    let mut tokens = TokenStream::new();

    let wher = input.write_where();
    let wher = wher.as_deref();

    let DekuDataStruct { imp, ident, fields } = DekuDataStruct::try_from(input)?;

    let seek = if let Some(num) = &input.seek_from_current {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                let seek_amt = i64::try_from(#num).expect("could not convert into i64");
                if let Err(e) = __deku_writer.seek(SeekFrom::Current(seek_amt)) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if let Some(num) = &input.seek_from_end {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                let seek_amt = i64::try_from(#num).expect("could not convert into i64");
                if let Err(e) = __deku_writer.seek(SeekFrom::End(seek_amt)) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if let Some(num) = &input.seek_from_start {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                let seek_amt = u64::try_from(#num).expect("could not convert into u64");
                if let Err(e) = __deku_writer.seek(SeekFrom::Start(seek_amt)) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if input.seek_rewind {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                if let Err(e) = __deku_writer.rewind() {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else {
        quote! {}
    };

    let magic_write = emit_magic_write(input);

    let field_writes = emit_field_writes(input, &fields, false, None, &ident)?;
    let field_updates = emit_field_updates(&fields, Some(quote! { self. }));

    let named = fields.style.is_struct();
    let unit = fields.style.is_unit();

    let field_idents = fields.iter().enumerate().filter_map(|(i, f)| {
        if !f.temp {
            Some(f.get_ident(i, true))
        } else {
            None
        }
    });

    let destructured = gen_struct_destruction(named, unit, &input.ident, field_idents);

    // Implement `DekuContainerWrite` for types that don't need a context
    if input.ctx.is_none() || (input.ctx.is_some() && input.ctx_default.is_some()) {
        #[cfg(all(feature = "alloc", feature = "bits"))]
        tokens.extend(quote! {
            #[automatically_derived]
             impl #imp core::convert::TryFrom<#ident> for ::#crate_::bitvec::BitVec<u8, ::#crate_::bitvec::Msb0> #wher {
                type Error = ::#crate_::DekuError;

                #[inline]
                fn try_from(input: #ident) -> core::result::Result<Self, Self::Error> {
                    use ::#crate_::DekuContainerWrite as _;
                    input.to_bits()
                }
            }
        });

        #[cfg(feature = "alloc")]
        tokens.extend(quote! {
            const _: () = {
                extern crate alloc;
                use alloc::vec::Vec;

                #[automatically_derived]
                impl #imp core::convert::TryFrom<#ident> for Vec<u8> #wher {
                    type Error = ::#crate_::DekuError;

                    #[inline]
                    fn try_from(input: #ident) -> core::result::Result<Self, Self::Error> {
                        ::#crate_::DekuContainerWrite::to_bytes(&input)
                    }
                }
            };
        });

        tokens.extend(quote! {
            #[automatically_derived]
            impl #imp ::#crate_::DekuContainerWrite for #ident #wher {}
        });
    }

    let (ctx_types, ctx_arg) = gen_ctx_types_and_arg(input.ctx.as_ref())?;

    let write_body = quote! {
        match *self {
            #destructured => {
                #seek
                #magic_write
                #(#field_writes)*

                Ok(())
            }
        }
    };

    tokens.extend(quote! {
        #[automatically_derived]
        impl #imp ::#crate_::DekuUpdate for #ident #wher {
            #[inline]
            fn update(&mut self) -> core::result::Result<(), ::#crate_::DekuError> {
                #(#field_updates)*

                Ok(())
            }
        }

        #[automatically_derived]
        impl #imp ::#crate_::DekuWriter<#ctx_types> for #ident #wher {
            #[allow(unused_variables)]
            #[inline]
            fn to_writer<W: ::#crate_::no_std_io::Write + ::#crate_::no_std_io::Seek>(&self, __deku_writer: &mut ::#crate_::writer::Writer<W>, #ctx_arg) -> core::result::Result<(), ::#crate_::DekuError> {
                #write_body
            }
        }
    });

    if input.ctx.is_some() && input.ctx_default.is_some() {
        let write_body = wrap_default_ctx(write_body, &input.ctx, &input.ctx_default);

        tokens.extend(quote! {
            #[automatically_derived]
            impl #imp ::#crate_::DekuWriter for #ident #wher {
                #[allow(unused_variables)]
                #[inline]
                fn to_writer<W: ::#crate_::no_std_io::Write + ::#crate_::no_std_io::Seek>(&self, __deku_writer: &mut ::#crate_::writer::Writer<W>, _: ()) -> core::result::Result<(), ::#crate_::DekuError> {
                    #write_body
                }
            }
        });
    }

    // println!("{}", tokens.to_string());
    Ok(tokens)
}

fn emit_enum(input: &DekuData) -> Result<TokenStream, syn::Error> {
    let crate_ = super::get_crate_name();
    let mut tokens = TokenStream::new();

    let DekuDataEnum {
        imp,
        wher,
        variants,
        ident,
        id,
        id_type,
        id_args,
    } = DekuDataEnum::try_from(input)?;

    let magic_write = emit_magic_write(input);

    let mut variant_writes = Vec::with_capacity(variants.len());
    let mut variant_updates = Vec::with_capacity(variants.len());

    let has_discriminant = variants.iter().any(|v| v.discriminant.is_some());

    for variant in variants {
        // check if the first field has an ident, if not, it's a unnamed struct
        let variant_is_named = variant
            .fields
            .fields
            .first()
            .and_then(|v| v.ident.as_ref())
            .is_some();

        let variant_ident = &variant.ident;
        let variant_writer = &variant.writer;

        let field_idents = variant.fields.iter().enumerate().filter_map(|(i, f)| {
            if !f.temp {
                Some(f.get_ident(i, true))
            } else {
                None
            }
        });

        let variant_id_write = if id.is_some() {
            quote! {
                // if we don't do this we may get a "unused variable" error if passed via `ctx`
                // i.e. #[deku(ctx = "my_id: u8", id = "my_id")]
                let _ = (#id);
            }
        } else if id_type.is_some() {
            if let Some(variant_id) = &variant.id {
                match variant_id {
                    Id::TokenStream(v) => {
                        quote! {
                            let mut __deku_variant_id: #id_type = #v;
                            __deku_variant_id.to_writer(__deku_writer, (#id_args))?;
                        }
                    }
                    Id::Int(v) => {
                        quote! {
                            let mut __deku_variant_id: #id_type = #v;
                            __deku_variant_id.to_writer(__deku_writer, (#id_args))?;
                        }
                    }
                    Id::Bool(v) => {
                        quote! {
                            let mut __deku_variant_id: #id_type = #v;
                            __deku_variant_id.to_writer(__deku_writer, (#id_args))?;
                        }
                    }
                    Id::LitByteStr(v) => {
                        quote! {
                            let mut __deku_variant_id: #id_type = *#v;
                            __deku_variant_id.to_writer(__deku_writer, (#id_args))?;
                        }
                    }
                }
            } else if variant.id_pat.is_some() && !variant.fields.is_empty() {
                // if the variant has fields, the first must be storing the id
                quote! {}
            } else if has_discriminant {
                match input.repr {
                    None => {
                        return Err(syn::Error::new(
                            variant.ident.span(),
                            "DekuWrite: `id_type` with non-unit variants requires primitive representation i.e. `repr(inttype)`",
                        ));
                    }
                    Some(repr) => {
                        if let Some(id_type) = id_type {
                            if let Some(id_type_repr) = from_token(id_type.clone()) {
                                if id_type_repr != repr {
                                    return Err(syn::Error::new(
                                        variant.ident.span(),
                                        "DekuWrite: `repr` must match `id_type`",
                                    ));
                                }
                            } else {
                                return Err(syn::Error::new(
                                    variant.ident.span(),
                                    "DekuWrite: `repr` must be specified on non-unit variants",
                                ));
                            }
                        }
                    }
                }
                quote! {
                    // https://doc.rust-lang.org/reference/items/enumerations.html#r-items.enum.discriminant.access-memory
                    let mut __deku_variant_id: #id_type = unsafe { *(&Self::#variant_ident as *const Self as *const #id_type) };
                    __deku_variant_id.to_writer(__deku_writer, (#id_args))?;
                }
            } else {
                return Err(syn::Error::new(
                    variant.ident.span(),
                    if variant.id_pat.is_some() && !has_discriminant {
                        "DekuWrite: cannot determine write `id`. must provide storage for the id or discriminant"
                    } else {
                        "DekuWrite: `id` must be specified on non-unit variants"
                    },
                ));
            }
        } else {
            // either `id` or `id_type` needs to be specified
            unreachable!();
        };

        let variant_match = super::gen_enum_init(variant_is_named, variant_ident, field_idents);

        let variant_write = if variant_writer.is_some() {
            quote! { #variant_writer ?; }
        } else {
            // With a user supplied `id`, the first field does not store the id
            let first_field_stores_id = variant.id_pat.is_some() && id.is_none();
            let field_writes = emit_field_writes(
                input,
                &variant.fields.as_ref(),
                first_field_stores_id,
                None,
                &ident,
            )?;

            quote! {
                {
                    #variant_id_write
                    #(#field_writes)*
                }
            }
        };

        let variant_field_updates = emit_field_updates(&variant.fields.as_ref(), None);

        variant_writes.push(quote! {
            Self :: #variant_match => {
                #variant_write
            }
        });

        variant_updates.push(quote! {
            Self :: #variant_match => {
                #(#variant_field_updates)*
            }
        });
    }

    // Implement `DekuContainerWrite` for types that don't need a context
    if input.ctx.is_none() || (input.ctx.is_some() && input.ctx_default.is_some()) {
        #[cfg(all(feature = "alloc", feature = "bits"))]
        tokens.extend(quote! {
            #[automatically_derived]
             impl #imp core::convert::TryFrom<#ident> for ::#crate_::bitvec::BitVec<u8, ::#crate_::bitvec::Msb0> #wher {
                type Error = ::#crate_::DekuError;

                #[inline]
                fn try_from(input: #ident) -> core::result::Result<Self, Self::Error> {
                    use ::#crate_::DekuContainerWrite as _;
                    input.to_bits()
                }
            }
        });

        #[cfg(feature = "alloc")]
        tokens.extend(quote! {
            const _: () = {
                extern crate alloc;
                use alloc::vec::Vec;

                #[automatically_derived]
                impl #imp core::convert::TryFrom<#ident> for Vec<u8> #wher {
                    type Error = ::#crate_::DekuError;

                    #[inline]
                    fn try_from(input: #ident) -> core::result::Result<Self, Self::Error> {
                        ::#crate_::DekuContainerWrite::to_bytes(&input)
                    }
                }
            };
        });

        tokens.extend(quote! {
            #[automatically_derived]
            impl #imp ::#crate_::DekuContainerWrite for #ident #wher {}
        });
    }

    let (ctx_types, ctx_arg) = gen_ctx_types_and_arg(input.ctx.as_ref())?;

    let write_body = quote! {
        #magic_write

        match self {
            #(#variant_writes),*
        }

        Ok(())
    };

    tokens.extend(quote! {
        #[automatically_derived]
        impl #imp ::#crate_::DekuUpdate for #ident #wher {
            #[inline]
            fn update(&mut self) -> core::result::Result<(), ::#crate_::DekuError> {
                match self {
                    #(#variant_updates),*
                }

                Ok(())
            }
        }

        #[automatically_derived]
        impl #imp ::#crate_::DekuWriter<#ctx_types> for #ident #wher {
            #[allow(unused_variables)]
            #[inline]
            fn to_writer<W: ::#crate_::no_std_io::Write + ::#crate_::no_std_io::Seek>(&self, __deku_writer: &mut ::#crate_::writer::Writer<W>, #ctx_arg) -> core::result::Result<(), ::#crate_::DekuError> {
                #write_body
            }
        }
    });

    if input.ctx.is_some() && input.ctx_default.is_some() {
        let write_body = wrap_default_ctx(write_body, &input.ctx, &input.ctx_default);

        tokens.extend(quote! {
            #[automatically_derived]
            impl #imp ::#crate_::DekuWriter for #ident #wher {
                #[allow(unused_variables)]
                #[inline]
                fn to_writer<W: ::#crate_::no_std_io::Write + ::#crate_::no_std_io::Seek>(&self, __deku_writer: &mut ::#crate_::writer::Writer<W>, _: ()) -> core::result::Result<(), ::#crate_::DekuError> {
                    #write_body
                }
            }
        });
    }

    // println!("{}", tokens.to_string());
    Ok(tokens)
}

fn emit_magic_write(input: &DekuData) -> TokenStream {
    let crate_ = super::get_crate_name();
    if let Some(magic) = &input.magic {
        quote! {
            ::#crate_::DekuWriter::to_writer(#magic, __deku_writer, ())?;
        }
    } else {
        quote! {}
    }
}

fn emit_field_writes(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    is_id_pat: bool,
    object_prefix: Option<TokenStream>,
    ident: &TokenStream,
) -> Result<Vec<TokenStream>, syn::Error> {
    let mut is_id_pat = is_id_pat;

    #[cfg(feature = "bits")]
    let runs = super::plan_bit_runs(input, fields, is_id_pat, super::RunUse::Write);
    #[cfg(feature = "bits")]
    let lsb_runs = super::plan_lsb_runs(input, fields, is_id_pat, super::RunUse::Write);

    let mut writes = Vec::with_capacity(fields.len());
    let mut i = 0;
    while i < fields.len() {
        #[cfg(feature = "bits")]
        if let Some(run) = lsb_runs.get(&i) {
            writes.push(emit_lsb_run_write(
                input,
                fields,
                i,
                run,
                &object_prefix,
                ident,
            )?);
            i += run.len();
            is_id_pat = false;
            continue;
        }

        #[cfg(feature = "bits")]
        if let Some(run) = runs.get(&i) {
            writes.push(emit_bit_run_write(
                input,
                fields,
                i,
                run,
                &object_prefix,
                ident,
            )?);
            i += run.len();
            is_id_pat = false;
            continue;
        }

        let f = fields.fields[i];
        #[cfg(feature = "bits")]
        writes.push(super::bit_field_bound(f));
        writes.push(emit_field_write(
            input,
            i,
            f,
            &object_prefix,
            ident,
            &mut is_id_pat,
        )?);
        i += 1;
    }

    Ok(writes)
}

/// The `assert` and the `assert_eq` of the field `f` at `i`, as its write
/// checks them before it writes.
fn write_assertions(
    f: &FieldData,
    i: usize,
    object_prefix: &Option<TokenStream>,
    ident: &str,
) -> (Option<TokenStream>, Option<TokenStream>) {
    let field_ident = f.get_ident(i, object_prefix.is_none());
    let field_ident_str = field_ident.to_string();
    let field_assert = f.assert.as_ref().map(|v| {
        let return_error = assertion_failed(v, ident, &field_ident_str, None);
        quote! {
            if (!(#v)) {
                #return_error
            } else {
                // do nothing
            }
        }
    });
    // A temp field without a `temp_value` has no value on write to compare
    let has_value = !f.temp || f.temp_value.is_some();
    let field_assert_eq = f.assert_eq.as_ref().filter(|_| has_value).map(|v| {
        let return_error = assertion_failed(v, ident, &field_ident_str, Some(&field_ident));
        quote! {
            if (!(*(#field_ident) == (#v))) {
                #return_error
            } else {
                // do nothing
            }
        }
    });
    (field_assert, field_assert_eq)
}

/// A little-endian `Lsb0` run of whole bytes: where no bits wait to be
/// written, each field's bits into one integer, the first field lowest,
/// written as little-endian bytes in one call. Otherwise the fields' own
/// writes.
#[cfg(feature = "bits")]
fn emit_lsb_run_write(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    start: usize,
    run: &[super::LsbRunField],
    object_prefix: &Option<TokenStream>,
    ident: &TokenStream,
) -> Result<TokenStream, syn::Error> {
    let crate_ = super::get_crate_name();
    let total: usize = run.iter().map(|field| field.bits).sum();
    let bytes = total / 8;
    let ident_str = ident.to_string();
    let mut fits = TokenStream::new();
    let mut checks = TokenStream::new();
    let mut terms = Vec::with_capacity(run.len());
    let mut fallback = TokenStream::new();
    let mut shift = 0usize;
    for (offset, field) in run.iter().enumerate() {
        let f = fields.fields[start + offset];
        let field_ident = f.get_ident(start + offset, object_prefix.is_none());
        let value = quote! { (*(#object_prefix #field_ident) as u64) };
        let bits = field.bits;
        // An invalid field must fail only after the preceding fields have
        // written. Select the per-field path before any traces or assertions.
        if field.can_overflow {
            let mask = super::low_mask(bits);
            fits.extend(quote! { && #value <= #mask });
        }
        checks.extend(super::trace_field(
            &crate_,
            "Writing",
            &ident_str,
            &field_ident,
        ));
        let (assert, assert_eq) = write_assertions(f, start + offset, object_prefix, &ident_str);
        checks.extend(assert);
        checks.extend(assert_eq);
        terms.push(quote! { (#value << #shift) });
        fallback.extend(emit_field_write(
            input,
            start + offset,
            f,
            object_prefix,
            ident,
            &mut false,
        )?);
        shift += bits;
    }
    Ok(quote! {
        if __deku_writer.is_aligned() #fits {
            #checks
            let __deku_lsb_run: u64 = #(#terms)|*;
            __deku_writer.write_lsb_run(&__deku_lsb_run.to_le_bytes()[..#bytes])?;
        } else {
            #fallback
        }
    })
}

/// Composes a run of adjacent fields into one integer and writes it once, the
/// mirror of the read side. Each field keeps its own "does the value fit" check,
/// which is the only per-field work the individual writes did.
#[cfg(feature = "bits")]
fn emit_bit_run_write(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    start: usize,
    run: &[super::BitRunField],
    object_prefix: &Option<TokenStream>,
    ident: &TokenStream,
) -> Result<TokenStream, syn::Error> {
    use super::{BitRunField, batch_condition, needs_fallback, sum_bits};

    let crate_ = super::get_crate_name();
    let refs: Vec<&BitRunField> = run.iter().collect();
    let total = sum_bits(&refs, &crate_);
    let ident_str = ident.to_string();

    let mut traces = TokenStream::new();
    let mut checks = TokenStream::new();
    // Allowing an assertion to start a run can defer a write that used
    // to happen before a later field's width error.
    let starts_with_assertion = super::has_assertion(fields.fields[start]);
    let mut fits: Vec<TokenStream> = Vec::new();
    let mut terms = Vec::with_capacity(run.len());
    let mut widths = Vec::with_capacity(run.len());
    for (offset, field) in run.iter().enumerate() {
        let f = fields.fields[start + offset];
        let field_ident = f.get_ident(start + offset, object_prefix.is_none());
        // How many bits of the run sit below this field.
        let shift = super::shift_of(&refs, offset, &crate_);
        let mask = field.mask(&crate_);

        traces.extend(super::trace_field(
            &crate_,
            "Writing",
            &ident_str,
            &field_ident,
        ));

        let (assert, assert_eq) = write_assertions(f, start + offset, object_prefix, &ident_str);
        checks.extend(assert);
        checks.extend(assert_eq);

        let value = match field {
            BitRunField::Primitive {
                bits,
                ordered,
                can_overflow,
                ..
            } => {
                let value = quote! { (*(#object_prefix #field_ident) as u64) };
                // Every field keeps the rejection its own write performed.
                // Where it fills its type this folds away at compile time.
                if *can_overflow {
                    if starts_with_assertion {
                        let mask = super::low_mask(*bits);
                        fits.push(quote! { #value <= #mask });
                    } else {
                        checks.extend(quote! {
                            ::#crate_::writer::check_bit_size::<#ordered>(#value, #bits)?;
                        });
                    }
                }
                value
            }
            // The type owns the "does this fit" question, so `to_bit_run` is
            // both value and check. Called in field order among the checks, so
            // the first failing field is the one reported, as unbatched.
            BitRunField::BitField { ty, .. } => {
                let value = quote::format_ident!("__deku_bit_field_{}", start + offset);
                checks.extend(quote! {
                    let #value: u64 =
                        <#ty as ::#crate_::DekuBitField>::to_bit_run(#object_prefix #field_ident)?;
                    // The mask below would silently drop the bits of an impl
                    // that breaks its contract.
                    debug_assert!(
                        #value & !#mask == 0,
                        "DekuBitField::to_bit_run returned bits above BITS",
                    );
                });
                quote! { #value }
            }
        };

        terms.push(quote! { ((#value & #mask) << #shift) });
        // Padding goes out as zero bits of its own width, as the padding write
        // of a field outside a run does.
        let (pad_before, pad_after) = field.padding();
        if pad_before != 0 {
            widths.push(quote! { #pad_before });
        }
        widths.push(field.bits(&crate_));
        if pad_after != 0 {
            widths.push(quote! { #pad_after });
        }
    }

    // A run of whole bytes on a writer at a byte boundary is plain bytes,
    // which one write serves. The bit writer takes them one byte at a time.
    let aligned_write = match run.iter().map(BitRunField::lit_span).sum::<Option<usize>>() {
        Some(total) if total % 8 == 0 => {
            let bytes = total / 8;
            let skip = 8 - bytes;
            quote! {
                if __deku_writer.is_aligned() {
                    __deku_writer.write_run_bytes(&__deku_bit_run.to_be_bytes()[#skip..])?;
                } else
            }
        }
        _ => quote! {},
    };
    let batched = quote! {
        #traces
        #checks
        let __deku_bit_run: u64 = #(#terms)|*;
        #aligned_write
        // A partial `Lsb0` leftover cannot be spliced onto in one go: the general
        // path reorders across a multi-byte write, so fall back per field.
        if __deku_writer.can_write_bits_uint_msb0() {
            __deku_writer.write_bits_uint_msb0(__deku_bit_run, #total)?;
        } else {
            __deku_writer.write_bits_uint_fields(__deku_bit_run, &[#(#widths),*])?;
        }
    };

    if !needs_fallback(run) && fits.is_empty() {
        return Ok(batched);
    }

    // The field writes the run replaces, for when it turns out not to fit.
    let mut fallback = TokenStream::new();
    let suffix_forms_run = run[1..].len() >= 2 && run[1..].iter().any(|field| !field.whole_width());
    if starts_with_assertion && suffix_forms_run {
        // Keep the asserted field's write before any suffix failure, and let
        // the suffix retain its own batch and width checks.
        fallback.extend(emit_field_write(
            input,
            start,
            fields.fields[start],
            object_prefix,
            ident,
            &mut false,
        )?);
        fallback.extend(emit_bit_run_write(
            input,
            fields,
            start + 1,
            &run[1..],
            object_prefix,
            ident,
        )?);
    } else {
        for offset in 0..run.len() {
            fallback.extend(emit_field_write(
                input,
                start + offset,
                fields.fields[start + offset],
                object_prefix,
                ident,
                &mut false,
            )?);
        }
    }
    let batch = batch_condition(run, &crate_);
    let fits = if fits.is_empty() {
        quote! { true }
    } else {
        quote! { #(#fits)&&* }
    };
    Ok(quote! {
        if const { #batch } && #fits {
            #batched
        } else {
            #fallback
        }
    })
}

fn emit_field_updates(
    fields: &Fields<&FieldData>,
    object_prefix: Option<TokenStream>,
) -> Vec<TokenStream> {
    fields
        .iter()
        .enumerate()
        .filter_map(|(i, f)| emit_field_update(i, f, &object_prefix))
        .collect()
}

fn emit_field_update(
    i: usize,
    f: &FieldData,
    object_prefix: &Option<TokenStream>,
) -> Option<TokenStream> {
    if f.temp {
        return None;
    }
    let field_ident = f.get_ident(i, object_prefix.is_none());
    let deref = if object_prefix.is_none() {
        Some(quote! { * })
    } else {
        None
    };

    f.update.as_ref().map(|field_update| {
        quote! {
            #deref #object_prefix #field_ident = ::core::convert::TryInto::try_into(#field_update)?;
        }
    })
}

fn emit_bit_byte_offsets(
    fields: &[&Option<TokenStream>],
) -> (Option<TokenStream>, Option<TokenStream>) {
    // determine if we should include `bit_offset` and `byte_offset`
    let byte_offset = if fields
        .iter()
        .any(|v| token_contains_string(v, "__deku_byte_offset"))
    {
        Some(quote! {
            let __deku_byte_offset = __deku_writer.bits_written / 8;
        })
    } else {
        None
    };

    let bit_offset = if fields
        .iter()
        .any(|v| token_contains_string(v, "__deku_bit_offset"))
        || byte_offset.is_some()
    {
        Some(quote! {
            let __deku_bit_offset = __deku_writer.bits_written;
        })
    } else {
        None
    };

    (bit_offset, byte_offset)
}

#[cfg(feature = "bits")]
fn emit_padding(bit_size: &TokenStream, bit_order: Option<&LitStr>) -> TokenStream {
    let crate_ = super::get_crate_name();
    const PAD: usize = crate::PAD_ARRAY_SIZE * 8;
    if let Some(bit_order) = bit_order {
        let order = gen_bit_order_from_str(bit_order).unwrap();
        quote! {
            {
                use core::convert::TryFrom;
                let mut __deku_pad = usize::try_from(#bit_size).map_err(|e|
                    ::#crate_::deku_error!(::#crate_::DekuError::InvalidParam, "Invalid padding param, cannot convert to usize", "{}", stringify!(#bit_size))
                )?;
                let __deku_pad_source = ::#crate_::bitvec::bitarr!(u8, ::#crate_::bitvec::Msb0; 0; #PAD);
                while __deku_pad > 0 {
                    let __deku_pad_chunk = core::cmp::min(__deku_pad_source.len(), __deku_pad);
                    __deku_writer.write_bits_order(&__deku_pad_source[..__deku_pad_chunk], #order)?;
                    __deku_pad -= __deku_pad_chunk;
                }
            }
        }
    } else {
        quote! {
            {
                use core::convert::TryFrom;
                let mut __deku_pad = usize::try_from(#bit_size).map_err(|e|
                    ::#crate_::deku_error!(::#crate_::DekuError::InvalidParam, "Invalid padding param, cannot convert to usize", "{}", stringify!(#bit_size))
                )?;
                let __deku_pad_source = ::#crate_::bitvec::bitarr!(u8, ::#crate_::bitvec::Msb0; 0; #PAD);
                while __deku_pad > 0 {
                    let __deku_pad_chunk = core::cmp::min(__deku_pad_source.len(), __deku_pad);
                    __deku_writer.write_bits(&__deku_pad_source[..__deku_pad_chunk])?;
                    __deku_pad -= __deku_pad_chunk;
                }
            }
        }
    }
}

// TODO: if this is a simple calculation such as "8 + 2", this could be const
#[cfg(not(feature = "bits"))]
fn emit_padding_bytes(bit_size: &TokenStream) -> TokenStream {
    let crate_ = super::get_crate_name();
    let pad = crate::PAD_ARRAY_SIZE;
    quote! {
        {
            use core::convert::TryFrom;
            let mut __deku_pad = usize::try_from(#bit_size).map_err(|e|
                ::#crate_::deku_error!(::#crate_::DekuError::InvalidParam, "Invalid padding param, cannot convert to usize", "{}", stringify!(#bit_size))
            )?;

            let __deku_pad_source = [0u8; #pad];
            while __deku_pad > 0 {
                let __deku_pad_chunk = core::cmp::min(__deku_pad_source.len(), __deku_pad);
                __deku_writer.write_bytes(&__deku_pad_source[..__deku_pad_chunk])?;
                __deku_pad -= __deku_pad_chunk;
            }
        }
    }
}

fn emit_field_write(
    input: &DekuData,
    i: usize,
    f: &FieldData,
    object_prefix: &Option<TokenStream>,
    ident: &TokenStream,
    is_id_pat: &mut bool,
) -> Result<TokenStream, syn::Error> {
    // If this is the storage field of the Enum id_pat, we use
    // the field args that were used for reading, to ensure that
    // the writing will be the same
    if *is_id_pat {
        // TODO: This should error on some attributes that don't make sense aren't used?
        // Such as magic, seek*
        let crate_ = super::get_crate_name();
        // Mirror gen_id_args' read-side precedence (id_endian -> enum endian) so a
        // hardcoded `endian="big"` or a bound `endian="endian"` reaches the write.
        let field_endian = input.id_endian.as_ref().or(input.endian.as_ref());
        #[cfg(feature = "bits")]
        let field_bits = input.bits.as_ref();
        #[cfg(not(feature = "bits"))]
        let field_bits = None;
        let field_bytes = input.bytes.as_ref();
        let field_bit_order = input.bit_order.as_ref();
        let field_ident = f.get_ident(i, object_prefix.is_none());

        let write_args =
            gen_field_args(field_endian, field_bits, field_bytes, None, field_bit_order)?;

        let ret = quote! {
            ::#crate_::DekuWriter::to_writer(#object_prefix #field_ident, __deku_writer, (#write_args))?;
        };

        // only the first field
        *is_id_pat = false;
        return Ok(ret);
    }

    let crate_ = super::get_crate_name();
    let field_endian = f.endian.as_ref().or(input.endian.as_ref());
    let field_bit_order = f.bit_order.as_ref().or(input.bit_order.as_ref());
    let magic_write = if let Some(magic) = &f.magic {
        quote! {
            ::#crate_::DekuWriter::to_writer(#magic, __deku_writer, ())?;
        }
    } else {
        quote! {}
    };

    let seek = if let Some(num) = &f.seek_from_current {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                if let Err(e) = __deku_writer.seek(SeekFrom::Current(i64::try_from(#num).unwrap())) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if let Some(num) = &f.seek_from_end {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                if let Err(e) = __deku_writer.seek(SeekFrom::End(i64::try_from(#num).unwrap())) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if let Some(num) = &f.seek_from_start {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                use ::#crate_::no_std_io::SeekFrom;
                if let Err(e) = __deku_writer.seek(SeekFrom::Start(u64::try_from(#num).unwrap())) {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else if f.seek_rewind {
        quote! {
            {
                use ::#crate_::no_std_io::Seek;
                if let Err(e) = __deku_writer.rewind() {
                    return Err(::#crate_::DekuError::Io(e.kind()));
                }
            }
        }
    } else {
        quote! {}
    };

    // fields to check usage of bit/byte offset
    let field_check_vars = [
        &f.writer,
        &f.cond,
        &f.ctx.as_ref().map(|v| quote!(#v)),
        &f.assert,
        &f.assert_eq,
    ];

    let (bit_offset, byte_offset) = emit_bit_byte_offsets(&field_check_vars);

    let ident = &ident.to_string();
    let field_writer = &f.writer;
    let field_ident = f.get_ident(i, object_prefix.is_none());

    let (field_assert, field_assert_eq) = write_assertions(f, i, object_prefix, ident);

    let trace_field_log = super::trace_field(&crate_, "Writing", ident, &field_ident);

    let field_write_func = if field_writer.is_some() {
        quote! { #field_writer }
    } else {
        let write_args = gen_field_args(
            field_endian,
            #[cfg(feature = "bits")]
            f.bits.as_ref(),
            #[cfg(not(feature = "bits"))]
            None,
            f.bytes.as_ref(),
            f.ctx.as_ref(),
            field_bit_order,
        )?;

        if f.temp {
            if f.temp_value.is_some() {
                quote! {
                    ::#crate_::DekuWriter::to_writer(#object_prefix &#field_ident, __deku_writer, (#write_args))
                }
            } else {
                quote! { core::result::Result::<(), ::#crate_::DekuError>::Ok(()) }
            }
        } else if super::deku_read::byte_array_len(input, f).is_some() {
            // One `write_all` for a plain byte array, but only with no partial
            // `Lsb0` leftover pending: splicing whole bytes onto one reorders
            // them. Whichever field came before leaves it, so this field's
            // `bit_order` cannot rule it out. Same guard as a batched run.
            #[cfg(feature = "bits")]
            let write = quote! {
                if __deku_writer.can_write_bits_uint_msb0() {
                    __deku_writer.write_bytes(&#object_prefix #field_ident[..])
                } else {
                    ::#crate_::DekuWriter::to_writer(#object_prefix #field_ident, __deku_writer, (#write_args))
                }
            };
            // Without `bits` nothing can leave a partial byte pending.
            #[cfg(not(feature = "bits"))]
            let write = quote! { __deku_writer.write_bytes(&#object_prefix #field_ident[..]) };
            write
        } else {
            quote! { ::#crate_::DekuWriter::to_writer(#object_prefix #field_ident, __deku_writer, (#write_args)) }
        }
    };

    #[cfg(feature = "bits")]
    let pad_bits_before = crate::macros::pad_bits(
        f.pad_bits_before.as_ref(),
        f.pad_bytes_before.as_ref(),
        field_bit_order,
        emit_padding,
    );
    #[cfg(feature = "bits")]
    let pad_bits_after = crate::macros::pad_bits(
        f.pad_bits_after.as_ref(),
        f.pad_bytes_after.as_ref(),
        field_bit_order,
        emit_padding,
    );

    #[cfg(not(feature = "bits"))]
    let pad_bits_before = crate::macros::pad_bytes(f.pad_bytes_before.as_ref(), emit_padding_bytes);

    #[cfg(not(feature = "bits"))]
    let pad_bits_after = crate::macros::pad_bytes(f.pad_bytes_after.as_ref(), emit_padding_bytes);

    let field_write_normal = quote! {
        #field_write_func ?;
    };

    let skipping_log = if cfg!(feature = "logging") {
        quote! {
            ::#crate_::log::trace!("skipping");
        }
    } else {
        quote! {}
    };

    let mut temp_decl = if f.temp {
        if let Some(temp_value) = &f.temp_value {
            let field_type = &f.ty;
            let internal_field_ident = gen_internal_field_ident(&field_ident);
            Some(quote! {
                let #internal_field_ident: #field_type = #temp_value;
                let #field_ident: &#field_type = &#internal_field_ident;
            })
        } else {
            None // Note: temp w/o temp_value with not work
        }
    } else {
        None
    };
    let field_write_tokens = match (&f.skip, &f.cond) {
        (Some(crate::SkipMode::All), Some(field_cond))
        | (Some(crate::SkipMode::Write), Some(field_cond)) => {
            // #[deku(skip, cond = "...")] or #[deku(skip(write), cond = "...")] ==> `skip` if `cond`
            quote! {
                if (#field_cond) {
                    #skipping_log
                   // skipping, no write
                } else {
                    #field_write_normal
                }
            }
        }
        (Some(crate::SkipMode::All), None) | (Some(crate::SkipMode::Write), None) => {
            // #[deku(skip)] or #[deku(skip(write))] ==> `skip` writing
            if field_assert.is_none() && field_assert_eq.is_none() {
                temp_decl = None;
            }
            quote! {
                #skipping_log
                // skipping, no write
            }
        }
        (Some(crate::SkipMode::Read), _) | (None, _) => {
            // #[deku(skip(read))] or no skip ==> write normally
            quote! {
                #field_write_normal
            }
        }
    };

    let field_write = quote! {
        #seek
        #magic_write
        #pad_bits_before

        #bit_offset
        #byte_offset

        #trace_field_log
        #temp_decl
        #field_assert
        #field_assert_eq

        #field_write_tokens

        #pad_bits_after
    };

    Ok(field_write)
}

#[cfg(test)]
#[cfg(feature = "bits")]
mod tests {
    use super::*;

    /// The `DekuWrite` impl the derive emits for `src`, as a token string.
    fn emitted(src: &str) -> String {
        let data = crate::DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        emit_deku_write(&data)
            .expect("input should emit")
            .to_string()
    }

    /// Three adjacent big-endian bit fields, which form one run.
    const RUN: &str = r#"#[deku(endian = "big")] struct Test {
        #[deku(bits = 2)] a: u8,
        #[deku(bits = 3)] b: u8,
        #[deku(bits = 3)] c: u8,
    }"#;

    /// The same widths, little-endian, so no run forms.
    const NO_RUN: &str = r#"#[deku(endian = "little")] struct Test {
        #[deku(bits = 2)] a: u8,
        #[deku(bits = 3)] b: u8,
        #[deku(bits = 3)] c: u8,
    }"#;

    #[test]
    fn the_emitted_write_makes_one_call_for_the_whole_run() {
        assert_eq!(emitted(RUN).matches("can_write_bits_uint_msb0").count(), 1);
    }

    #[test]
    fn without_a_run_no_batched_write_is_emitted() {
        assert_eq!(
            emitted(NO_RUN).matches("can_write_bits_uint_msb0").count(),
            0
        );
    }

    #[test]
    fn a_field_that_cannot_overflow_gets_no_check() {
        // Whole bytes fill their type and bools are 0 or 1: neither can overflow.
        let src = r#"#[deku(endian = "big")] struct Test { a: u8, b: u16 }"#;
        assert_eq!(emitted(src).matches("check_bit_size").count(), 0);

        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 1)] flag: bool,
            #[deku(bits = 7)] rest: u8,
        }"#;
        // Only `rest` is narrower than its type.
        assert_eq!(emitted(src).matches("check_bit_size").count(), 1);
    }

    #[test]
    fn every_field_in_a_run_keeps_its_overflow_check() {
        // Folding three fields into one integer must not lose the per-field check.
        assert_eq!(emitted(RUN).matches("check_bit_size").count(), 3);
    }

    #[test]
    fn a_run_inside_an_enum_variant_is_written_in_one_call() {
        let src = r#"
        #[deku(id_type = "u8", endian = "big")]
        enum Test {
            #[deku(id = 1)]
            A {
                #[deku(bits = 4)] a: u8,
                #[deku(bits = 4)] b: u8,
            },
        }"#;
        assert_eq!(emitted(src).matches("can_write_bits_uint_msb0").count(), 1);
    }
}
