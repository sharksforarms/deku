use darling::ast::Fields;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, quote};
use syn::Lifetime;
#[cfg(feature = "bits")]
use syn::LitStr;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::Comma;

use crate::Num;
use crate::{DekuData, FieldData};

#[cfg(feature = "bits")]
#[cfg(feature = "bits")]
pub(crate) mod deku_bit_field;
pub(crate) mod deku_read;
pub(crate) mod deku_size;
pub(crate) mod deku_write;

#[cfg(feature = "proc-macro-crate")]
fn get_crate_name() -> Ident {
    let found_crate =
        proc_macro_crate::crate_name("deku").unwrap_or(proc_macro_crate::FoundCrate::Itself);

    let crate_name = match found_crate {
        proc_macro_crate::FoundCrate::Itself => "deku".to_string(),
        proc_macro_crate::FoundCrate::Name(name) => name,
    };

    Ident::new(&crate_name, Span::call_site())
}

// proc-macro-crate depends on std, for no_std, use default name. Sorry.
#[cfg(not(feature = "proc-macro-crate"))]
fn get_crate_name() -> Ident {
    Ident::new("deku", Span::call_site())
}

/// Keep per-field tracing identical for individual and batched operations.
fn trace_field(crate_: &Ident, action: &str, ident: &str, field: &TokenStream) -> TokenStream {
    if cfg!(feature = "logging") {
        let field = field.to_string();
        quote! { ::#crate_::log::trace!("{}: {}.{}", #action, #ident, #field); }
    } else {
        TokenStream::new()
    }
}

/// Generate enum initialization TokenStream
/// Cases:
/// - No (non-temp) fields: `MyEnum {}`
///   Braced syntax is valid for unit (`Variant`), tuple (`Variant()`) and struct variants alike.
/// - Named: `MyEnum { field_idents }`
/// - Unnamed:  `MyEnum ( field_idents )`
fn gen_enum_init<V: ToTokens, I: ToTokens>(
    is_named: bool,
    enum_variant: V,
    field_idents: impl Iterator<Item = I>,
) -> TokenStream {
    let mut field_idents = field_idents.peekable();
    if field_idents.peek().is_none() {
        return quote! { #enum_variant {} };
    }

    if is_named {
        quote! {
            #enum_variant {
                #(#field_idents),*
            }
        }
    } else {
        quote! {
            #enum_variant (
                #(#field_idents),*
            )
        }
    }
}

/// Generate struct initialization TokenStream
/// Cases:
/// - No fields: `Self {}`
/// - Named: `Self { field_idents }`
/// - Unnamed:  `Self ( field_idents )`
fn gen_struct_init<I: ToTokens>(
    is_named: bool,
    field_idents: impl Iterator<Item = I>,
) -> TokenStream {
    let mut field_idents = field_idents.peekable();
    if field_idents.peek().is_none() {
        return quote! { Self {} };
    }

    if is_named {
        quote! {
            Self {
                #(#field_idents),*
            }
        }
    } else {
        quote! {
            Self (
                #(#field_idents),*
            )
        }
    }
}

/// Generate struct destruction
///
/// - Named: `#ident { ref fields }`
/// - Unnamed: `#ident ( ref fields )`
fn gen_struct_destruction<I: ToTokens, F: ToTokens>(
    named: bool,
    unit: bool,
    ident: I,
    field_idents: impl Iterator<Item = F>,
) -> TokenStream {
    if unit {
        quote! {
            #ident
        }
    } else if named {
        quote! {
            #ident {
                #(ref #field_idents),*
            }
        }
    } else {
        quote! {
            #ident (
                #(ref #field_idents),*
            )
        }
    }
}

/// Convert a field ident to internal ident:
/// `a` -> `__deku_a`
fn gen_internal_field_ident(ident: &TokenStream) -> TokenStream {
    // Concat token: https://github.com/rust-lang/rust/issues/29599
    let span = ident.span();
    let s = ident.to_string();
    let mut name = "__deku___".to_owned();
    // If its a raw identifier, we must remove 'r#'
    name.push_str(s.strip_prefix("r#").unwrap_or(&s));

    syn::Ident::new(&name, span).to_token_stream()
}

/// Map all field indents to internal idents
///
/// - Named: `{ a: __deku_a }`
/// - Unnamed: `( __deku_a )`
fn gen_internal_field_idents<'a>(
    named: bool,
    idents: impl Iterator<Item = &'a TokenStream> + 'a,
) -> impl Iterator<Item = TokenStream> + 'a {
    idents.map(move |i| {
        if named {
            let h = gen_internal_field_ident(i);
            quote! {#i: #h}
        } else {
            gen_internal_field_ident(i)
        }
    })
}

fn split_ctx_to_pats_and_types(
    ctx: &Punctuated<syn::FnArg, syn::token::Comma>,
) -> syn::Result<Vec<(&syn::Pat, &syn::Type)>> {
    // `()` or `(u8, u32)`
    ctx.iter()
        .map(|arg| {
            match arg {
                syn::FnArg::Typed(pat_type) => Ok((pat_type.pat.as_ref(), pat_type.ty.as_ref())),
                // a self is unacceptable
                syn::FnArg::Receiver(r) => Err(syn::Error::new(r.span(), "Unacceptable context")),
            }
        })
        .collect::<Result<Vec<_>, _>>()
}

/// Generate ctx types and argument
///
/// - Empty: arg: `(): ()`, type: `()`
/// - One: arg: `a: usize`, type: `usize`
/// - Other: arg: `(a, b, ...): (u8, u8, ...)`, type: `(u8, u8, ...)`
fn gen_ctx_types_and_arg(
    ctx: Option<&Punctuated<syn::FnArg, syn::token::Comma>>,
) -> syn::Result<(TokenStream, TokenStream)> {
    if let Some(ctx) = ctx {
        let pats_types = split_ctx_to_pats_and_types(ctx)?;

        if pats_types.len() == 1 {
            // remove parens for single item
            let (pat, ty) = pats_types[0];
            Ok((quote! {#ty}, quote! {#pat:#ty}))
        } else {
            let pats = pats_types.iter().map(|(pat, _)| pat);
            let types = pats_types.iter().map(|(_, ty)| ty);

            // "a: u8, b: usize" -> (u8, usize)
            let types_cpy = types.clone();
            let ctx_types = quote! {(#(#types_cpy),*)};
            // "a: u8, b: usize" -> (a, b): (u8, usize)
            let ctx_arg = quote! {(#(#pats),*): (#(#types),*)};

            Ok((ctx_types, ctx_arg))
        }
    } else {
        Ok((quote! {()}, quote! {_: ()}))
    }
}

/// Generate type from matching ident from `id` in `ctx`
///
/// - #[deku(ctx = "test: u16, my_id: u8", id = "my_id")], will return `u8`
/// - #[deku(ctx = "test: u16, my_id: u8", id = "my_id, test")], will return `u8, u16`
fn gen_type_from_ctx_id(
    ctx: &Punctuated<syn::FnArg, syn::token::Comma>,
    id: &crate::Id,
) -> Option<TokenStream> {
    let parser = Punctuated::<Ident, Comma>::parse_terminated;
    let Ok(s) = parser.parse(id.to_token_stream().into()) else {
        return None;
    };
    let mut matching_types = quote! {};
    for s in s {
        let id = syn::Ident::new(&s.to_string(), id.span());

        let types = ctx.iter().find_map(|arg| {
            let mut t = None;
            if let syn::FnArg::Typed(pat_type) = arg
                && let syn::Pat::Ident(ident) = &*pat_type.pat
                && id == ident.ident
            {
                let mut pat_type = pat_type.clone();
                if let syn::Type::Reference(r) = pat_type.ty.as_mut() {
                    r.lifetime = Some(Lifetime::new("'__deku", Span::call_site()));
                }
                let ty = &pat_type.ty;
                t = Some(quote! {#ty});
            }

            t
        });
        if matching_types.is_empty() {
            matching_types = quote! {#matching_types #types};
        } else {
            matching_types = quote! {#matching_types, #types};
        }
    }

    if matching_types.is_empty() {
        None
    } else {
        Some(matching_types)
    }
}

/// Generate argument for `id`:
/// `#deku(endian = "big", bits = 1)` -> `Endian::Big, BitSize(1)`
/// `#deku(endian = "big", bytes = 1)` -> `Endian::Big, ByteSize(1)`
pub(crate) fn gen_id_args(
    endian: Option<&syn::LitStr>,
    id_endian: Option<&syn::LitStr>,
    bits: Option<&Num>,
    bytes: Option<&Num>,
    bit_order: Option<&syn::LitStr>,
) -> syn::Result<TokenStream> {
    let crate_ = get_crate_name();
    let endian = id_endian
        .map(gen_endian_from_str)
        .or_else(|| endian.map(gen_endian_from_str))
        .transpose()?;
    let bits = bits.map(|n| quote! {::#crate_::ctx::BitSize(#n)});
    let bytes = bytes.map(|n| quote! {::#crate_::ctx::ByteSize(#n)});
    let bit_order = bit_order.map(gen_bit_order_from_str).transpose()?;

    // FIXME: Should be `into_iter` here, see https://github.com/rust-lang/rust/issues/66145.
    let id_args = [
        endian.as_ref(),
        bits.as_ref(),
        bytes.as_ref(),
        bit_order.as_ref(),
    ]
    .iter()
    .filter_map(|i| *i)
    .collect::<Vec<_>>();

    match &id_args[..] {
        [arg] => Ok(quote! {#arg}),
        args => Ok(quote! {#(#args),*}),
    }
}

/// Generate argument for fields:
///
/// `#deku(endian = "big", bits = 1, ctx = "a")` -> `Endian::Big, BitSize(1), a`
/// `#deku(endian = "big", bytes = 1, ctx = "a")` -> `Endian::Big, ByteSize(1), a`
fn gen_field_args(
    endian: Option<&syn::LitStr>,
    bits: Option<&Num>,
    bytes: Option<&Num>,
    ctx: Option<&Punctuated<syn::Expr, syn::token::Comma>>,
    bit_order: Option<&syn::LitStr>,
) -> syn::Result<TokenStream> {
    let crate_ = get_crate_name();
    let endian = endian.map(gen_endian_from_str).transpose()?;
    let bits = bits.map(|n| quote! {::#crate_::ctx::BitSize(#n)});
    let bytes = bytes.map(|n| quote! {::#crate_::ctx::ByteSize(#n)});
    let bit_order = bit_order.map(gen_bit_order_from_str).transpose()?;
    let ctx = ctx.map(|c| quote! {#c});

    // FIXME: Should be `into_iter` here, see https://github.com/rust-lang/rust/issues/66145.
    // TODO: the order here should be documented
    let field_args = [
        endian.as_ref(),
        bits.as_ref(),
        bytes.as_ref(),
        bit_order.as_ref(),
        ctx.as_ref(),
    ]
    .iter()
    .filter_map(|i| *i)
    .collect::<Vec<_>>();

    // Because `impl DekuRead<'_, (T1, T2)>` but `impl DekuRead<'_, T1>`(not tuple)
    match &field_args[..] {
        [arg] => Ok(quote! {#arg}),
        args => Ok(quote! {#(#args),*}),
    }
}

/// Generate bit_order tokens from string: `lsb` -> `Order::Lsb0`.
fn gen_bit_order_from_str(s: &syn::LitStr) -> syn::Result<TokenStream> {
    let crate_ = get_crate_name();
    match s.value().as_str() {
        "lsb" => Ok(quote! {::#crate_::ctx::Order::Lsb0}),
        "msb" => Ok(quote! {::#crate_::ctx::Order::Msb0}),
        _ => {
            // treat as variable, possibly from `ctx`
            let v: TokenStream = s.value().parse()?;
            Ok(quote! {#v})
        }
    }
}

/// Generate endian tokens from string: `big` -> `Endian::Big`.
fn gen_endian_from_str(s: &syn::LitStr) -> syn::Result<TokenStream> {
    let crate_ = get_crate_name();
    match s.value().as_str() {
        "little" => Ok(quote! {::#crate_::ctx::Endian::Little}),
        "big" => Ok(quote! {::#crate_::ctx::Endian::Big}),
        _ => {
            // treat as variable, possibly from `ctx`
            let v: TokenStream = s.value().parse()?;
            Ok(quote! {#v})
        }
    }
}

/// Wraps a TokenStream with a closure providing access to `ctx` variables when
/// `ctx_default` is provided
fn wrap_default_ctx(
    body: TokenStream,
    ctx: &Option<syn::punctuated::Punctuated<syn::FnArg, syn::token::Comma>>,
    ctx_default: &Option<Punctuated<syn::Expr, syn::token::Comma>>,
) -> TokenStream {
    if let (Some(ctx), Some(ctx_default)) = (ctx, ctx_default) {
        // wrap in a function to make `ctx` variables in scope
        quote! {
            |#ctx| -> ::core::result::Result<_, _> {
                #body
            }(#ctx_default)
        }
    } else {
        body
    }
}

/// Returns true if the literal substring `s` is in the token
fn token_contains_string(tok: &Option<TokenStream>, s: &str) -> bool {
    tok.as_ref()
        .map(|v| {
            let v = v.to_string();
            v.contains(s)
        })
        .unwrap_or(false)
}

#[cfg(feature = "bits")]
fn pad_bits(
    bits: Option<&TokenStream>,
    bytes: Option<&TokenStream>,
    bit_order: Option<&LitStr>,
    emit_padding: fn(&TokenStream, bit_order: Option<&LitStr>) -> TokenStream,
) -> TokenStream {
    match (bits, bytes) {
        (Some(pad_bits), Some(pad_bytes)) => {
            emit_padding(&quote! { (#pad_bits) + ((#pad_bytes) * 8) }, bit_order)
        }
        (Some(pad_bits), None) => emit_padding(pad_bits, bit_order),
        (None, Some(pad_bytes)) => emit_padding(&quote! {((#pad_bytes) * 8)}, bit_order),
        (None, None) => quote!(),
    }
}

#[cfg(not(feature = "bits"))]
fn pad_bytes(
    bytes: Option<&TokenStream>,
    emit_padding: fn(&TokenStream) -> TokenStream,
) -> TokenStream {
    match bytes {
        Some(pad_bytes) => emit_padding(&quote! {((#pad_bytes))}),
        None => quote!(),
    }
}

/// assertion is false, raise error
fn assertion_failed(
    v: &TokenStream,
    ident: &str,
    field_ident_str: &str,
    field_ident: Option<&TokenStream>,
) -> TokenStream {
    let crate_ = get_crate_name();
    let stringify = if let Some(field_ident) = field_ident {
        quote! { stringify!(#field_ident == #v) }
    } else {
        quote! { stringify!(#v) }
    };
    {
        quote! {
            return Err(::#crate_::deku_error!(::#crate_::DekuError::Assertion, "Field failed assertion", "{}.{}: {}", #ident, #field_ident_str, #stringify));
        }
    }
}

/// The error for an enum id matching no variant, shared by the enum reader and
/// a derived `DekuBitField` so that both report it alike.
pub(crate) fn no_variant_error(crate_: &Ident, ident_as_string: &str) -> TokenStream {
    quote! {
        ::#crate_::deku_error!(
            ::#crate_::DekuError::Parse,
            "Could not match enum variant",
            "ID {:?} not found on {}",
            __deku_variant_id,
            #ident_as_string
        )
    }
}

/// The width of the unsigned primitive named `name`, the integers a run and a
/// `DekuBitField` id can hold.
#[cfg(feature = "bits")]
pub(crate) fn unsigned_width(name: &str) -> Option<usize> {
    let bits = match name {
        "u8" => u8::BITS,
        "u16" => u16::BITS,
        "u32" => u32::BITS,
        "u64" => u64::BITS,
        _ => return None,
    };
    Some(bits as usize)
}

/// A mask of the low `bits` bits, up to all 64.
#[cfg(feature = "bits")]
pub(crate) fn low_mask(bits: usize) -> u64 {
    if bits == u64::BITS as usize {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

/// One field of a contiguous big-endian `Msb0` bit-field run.
#[cfg(feature = "bits")]
pub(crate) enum BitRunField {
    /// A plain unsigned primitive or `bool`: the width is known here, and the
    /// bits become a value with a shift, a mask and a cast.
    Primitive {
        bits: usize,
        ty: syn::Type,
        /// Field takes the `Order`-carrying write impl, which words overflow
        /// differently.
        ordered: bool,
        /// Whether a value can exceed `bits` at all. If not, no check is emitted.
        can_overflow: bool,
        /// True for a primitive at full width with no padding.
        whole_width: bool,
        /// The bits of `pad_bits_before`, which the run reads and drops.
        pad_before: usize,
        /// The bits of `pad_bits_after`, which the run reads and drops.
        pad_after: usize,
    },
    /// A `bit_field` field, whose type implements `DekuBitField`. Only the
    /// compiler knows the width, and the bits become a value through the trait.
    BitField {
        ty: syn::Type,
        /// The bits of `pad_bits_before`, which the run reads and drops.
        pad_before: usize,
        /// The bits of `pad_bits_after`, which the run reads and drops.
        pad_after: usize,
    },
}

#[cfg(feature = "bits")]
impl BitRunField {
    /// The width as a literal, for the fields whose width is known here.
    pub(crate) fn lit_bits(&self) -> Option<usize> {
        match self {
            Self::Primitive { bits, .. } => Some(*bits),
            Self::BitField { .. } => None,
        }
    }

    /// The width as an expression, which for a `DekuBitField` defers to the
    /// associated constant.
    pub(crate) fn bits(&self, crate_: &Ident) -> TokenStream {
        match self {
            Self::Primitive { bits, .. } => quote! { #bits },
            Self::BitField { ty, .. } => quote! { <#ty as ::#crate_::DekuBitField>::BITS },
        }
    }

    /// The bits of padding before and after the field.
    pub(crate) fn padding(&self) -> (usize, usize) {
        match self {
            Self::Primitive {
                pad_before,
                pad_after,
                ..
            } => (*pad_before, *pad_after),
            Self::BitField {
                pad_before,
                pad_after,
                ..
            } => (*pad_before, *pad_after),
        }
    }

    /// The bits the field takes in its run, with its padding, as a literal
    /// where the width is known here.
    pub(crate) fn lit_span(&self) -> Option<usize> {
        let (before, after) = self.padding();
        Some(before + self.lit_bits()? + after)
    }

    /// The bits the field takes in its run, with its padding.
    pub(crate) fn span(&self, crate_: &Ident) -> TokenStream {
        let (before, after) = self.padding();
        let bits = self.bits(crate_);
        match before + after {
            0 => bits,
            padding => quote! { (#bits + #padding) },
        }
    }

    /// A mask of the field's low `bits` bits.
    pub(crate) fn mask(&self, crate_: &Ident) -> TokenStream {
        match self {
            Self::Primitive { bits, .. } => {
                let mask = low_mask(*bits);
                quote! { #mask }
            }
            // Via `u128` so that a full 64-bit width does not overflow the shift.
            Self::BitField { ty, .. } => quote! {
                (((1u128 << <#ty as ::#crate_::DekuBitField>::BITS) - 1) as u64)
            },
        }
    }

    /// A full-width primitive without padding. For `bit_field`, the
    /// generated batch condition checks the trait width instead.
    fn whole_width(&self) -> bool {
        matches!(
            self,
            Self::Primitive {
                whole_width: true,
                ..
            }
        )
    }
}

/// Widths of a run of adjacent fields that one read can serve.
#[cfg(feature = "bits")]
pub(crate) type BitRun = Vec<BitRunField>;

/// Sums the spans of `fields`, padding included, as a literal where every
/// width is known here and as a constant expression otherwise.
#[cfg(feature = "bits")]
pub(crate) fn sum_bits(fields: &[&BitRunField], crate_: &Ident) -> TokenStream {
    if let Some(total) = fields.iter().map(|f| f.lit_span()).sum::<Option<usize>>() {
        return quote! { #total };
    }
    let terms = fields.iter().map(|f| f.span(crate_));
    quote! { (#(#terms)+*) }
}

/// The bits of the run below the field at `offset`: the spans of the fields
/// after it, and its own `pad_bits_after`.
#[cfg(feature = "bits")]
pub(crate) fn shift_of(fields: &[&BitRunField], offset: usize, crate_: &Ident) -> TokenStream {
    let after = sum_bits(&fields[offset + 1..], crate_);
    match fields[offset].padding().1 {
        0 => after,
        pad => quote! { (#after + #pad) },
    }
}

/// The value of `field` out of the run `run`, where `shift` bits of the run
/// sit below it.
#[cfg(feature = "bits")]
pub(crate) fn extract_run_field(
    field: &BitRunField,
    run: &TokenStream,
    shift: &TokenStream,
    crate_: &Ident,
) -> TokenStream {
    match field {
        BitRunField::Primitive { bits, ty, .. } => {
            let mask = field.mask(crate_);
            // `as` cannot produce a bool, so a bool field is compared rather
            // than cast.
            if is_bool(ty) {
                if *bits == 1 {
                    // One bit is 0 or 1: nothing to reject.
                    quote! { ((#run >> #shift) & 1) != 0 }
                } else {
                    // Wider bools reject anything but 0 and 1, as `impls::bool` does.
                    quote! {
                        match (#run >> #shift) & #mask {
                            0 => false,
                            1 => true,
                            __deku_bool => return Err(::#crate_::deku_error!(
                                ::#crate_::DekuError::Parse,
                                "cannot parse bool value",
                                "{}",
                                __deku_bool as u8
                            )),
                        }
                    }
                }
            } else {
                quote! { ((#run >> #shift) & #mask) as #ty }
            }
        }
        // `from_bit_run` masks off the bits above its own, so the shift is
        // all this side owes it.
        BitRunField::BitField { ty, .. } => quote! {
            <#ty as ::#crate_::DekuBitField>::from_bit_run(#run >> #shift)?
        },
    }
}

/// Requires the trait of a `bit_field` outside a run too, so a wrong attribute
/// cannot hide until a neighbour changes.
#[cfg(feature = "bits")]
pub(crate) fn bit_field_bound(f: &FieldData) -> TokenStream {
    if !f.bit_field {
        return TokenStream::new();
    }
    let crate_ = get_crate_name();
    let ty = &f.ty;
    quote! { let _ = <#ty as ::#crate_::DekuBitField>::BITS; }
}

/// True for a run whose widths are not all known here, which is emitted with a
/// fallback to the individual reads or writes.
#[cfg(feature = "bits")]
pub(crate) fn needs_fallback(run: &[BitRunField]) -> bool {
    run.iter().any(|f| f.lit_bits().is_none())
}

/// The constant condition choosing a run's batched path over its fallback: each
/// trait width is from 1 to 64, the run fits one 64-bit read, and it holds a
/// packed field. A run of only whole bytes keeps the individual reads, as
/// `plan_bit_runs` decides for primitives.
#[cfg(feature = "bits")]
pub(crate) fn batch_condition(run: &[BitRunField], crate_: &Ident) -> TokenStream {
    let refs: Vec<&BitRunField> = run.iter().collect();
    let total = sum_bits(&refs, crate_);
    let widths: Vec<TokenStream> = run
        .iter()
        .filter(|f| f.lit_bits().is_none())
        .map(|f| f.bits(crate_))
        .collect();
    let packed_primitive = run
        .iter()
        .any(|f| f.lit_bits().is_some() && !f.whole_width());
    let padded = run.iter().any(|f| f.padding() != (0, 0));
    let packed = if packed_primitive || padded {
        TokenStream::new()
    } else {
        quote! { && (#(#widths % 8 != 0)||*) }
    };
    // Each width is bounded before the total is summed, so an absurd `BITS`
    // short-circuits to the fallback instead of overflowing the sum.
    quote! { #(#widths != 0 && #widths <= 64 &&)* #total <= 64 #packed }
}

/// Zero for absent padding, the literal width if it fits in `usize`, or
/// `None` for other expressions (including named constants).
#[cfg(feature = "bits")]
fn literal_padding(pad: Option<&TokenStream>) -> Option<usize> {
    match pad {
        None => Some(0),
        Some(tokens) => syn::parse2::<syn::LitInt>(tokens.clone())
            .ok()?
            .base10_parse()
            .ok(),
    }
}

/// A plain `bool`, which a run compares rather than casts.
#[cfg(feature = "bits")]
fn is_bool(ty: &syn::Type) -> bool {
    matches!(ty, syn::Type::Path(p) if p.qself.is_none() && p.path.is_ident("bool"))
}

/// Check a big-endian `Msb0` field for bit batching. Unsigned integers
/// and booleans can use their full width or a literal bit count. Fields
/// marked `bit_field` supply their own width.
#[cfg(feature = "bits")]
pub(crate) fn run_field(input: &DekuData, f: &FieldData) -> Option<BitRunField> {
    if f.any_field_set_incompatible_with_bit_run() {
        return None;
    }

    // Big-endian must be explicit: with no attribute the context endian is the
    // target's, which is little on x86.
    let endian = f.endian.as_ref().or(input.endian.as_ref())?;
    if endian.value() != "big" {
        return None;
    }

    // Only `Msb0` batches: absent is the default and fine, "lsb" is not, and
    // anything else is a ctx parameter name forwarded as a runtime order, which
    // could be either at run time.
    let explicit_order = f.bit_order.as_ref().or(input.bit_order.as_ref());
    if let Some(order) = explicit_order
        && order.value() != "msb"
    {
        return None;
    }
    // Which overflow wording this field's own write would have used.
    let ordered = explicit_order.is_some();

    // The run discards padding on read and emits zeros on write.
    let pad_before = literal_padding(f.pad_bits_before.as_ref())?;
    let pad_after = literal_padding(f.pad_bits_after.as_ref())?;
    // Whole bytes of padding can trigger a seek, which may succeed past
    // EOF on a cursor or fail on an unseekable stream.
    if pad_before >= 8 || pad_after >= 8 {
        return None;
    }

    // The width lives on the trait. `FieldData::validate` rejects a `bits`
    // alongside it.
    if f.bit_field {
        return Some(BitRunField::BitField {
            ty: f.ty.clone(),
            pad_before,
            pad_after,
        });
    }

    let width = match &f.ty {
        syn::Type::Path(p) if p.qself.is_none() => match p.path.get_ident()?.to_string().as_str() {
            // `impls::bool` delegates to `u8`, so a bool is a byte unless
            // `bits` narrows it. Flags in a packed header are usually `bits = 1`.
            "bool" => u8::BITS as usize,
            name => unsigned_width(name)?,
        },
        _ => return None,
    };

    let bits = match f.bits.as_ref() {
        Some(crate::Num::LitInt(lit)) => lit.base10_parse::<usize>().ok()?,
        Some(crate::Num::TokenStream(_)) => return None,
        // A plain big-endian integer field is exactly `bits = width`: when the
        // cursor is byte-aligned it is a big-endian byte read, and when it is not,
        // deku already routes it through `read_bits_into` for the same `width`
        // bits, most-significant first.
        None => width,
    };
    if bits == 0 || bits > width {
        return None;
    }

    // Neither a value filling its type nor a bool can exceed its width.
    let can_overflow = bits < width && !is_bool(&f.ty);

    Some(BitRunField::Primitive {
        bits,
        ty: f.ty.clone(),
        ordered,
        can_overflow,
        whole_width: bits == width && pad_before == 0 && pad_after == 0,
        pad_before,
        pad_after,
    })
}

/// Return the literal bit width of an eligible big-endian `Msb0` enum ID.
/// The width check uses the type name as written, before Rust resolves aliases.
#[cfg(feature = "bits")]
pub(crate) fn const_id_bits(input: &DekuData) -> Option<usize> {
    let id_type = syn::parse2::<syn::Ident>(input.id_type.clone()?).ok()?;
    let width = match id_type.to_string().as_str() {
        "u8" => u8::BITS as usize,
        "u16" => u16::BITS as usize,
        "u32" => u32::BITS as usize,
        "u64" => u64::BITS as usize,
        _ => return None,
    };
    if input.bytes.is_some() {
        return None;
    }
    let endian = input.id_endian.as_ref().or(input.endian.as_ref())?;
    if endian.value() != "big" {
        return None;
    }
    if let Some(order) = input.bit_order.as_ref()
        && order.value() != "msb"
    {
        return None;
    }
    let bits = match input.bits.as_ref()? {
        crate::Num::LitInt(lit) => lit.base10_parse::<usize>().ok()?,
        crate::Num::TokenStream(_) => return None,
    };
    (1..=width).contains(&bits).then_some(bits)
}

/// The constant-width bit reader requires the `bits` feature.
#[cfg(not(feature = "bits"))]
pub(crate) fn const_id_bits(_: &DekuData) -> Option<usize> {
    None
}

/// One field of a little-endian `Lsb0` run: its width and its type.
#[cfg(feature = "bits")]
pub(crate) struct LsbRunField {
    pub(crate) bits: usize,
    pub(crate) ty: syn::Type,
    pub(crate) can_overflow: bool,
}

/// A little-endian `Lsb0` unsigned integer with literal or implicit width,
/// or one bit of a `bool`.
#[cfg(feature = "bits")]
fn lsb_run_field(input: &DekuData, f: &FieldData) -> Option<LsbRunField> {
    if f.any_field_set_incompatible_with_bit_run()
        || f.bit_field
        || f.pad_bits_before.is_some()
        || f.pad_bits_after.is_some()
    {
        return None;
    }
    let endian = f.endian.as_ref().or(input.endian.as_ref())?;
    let order = f.bit_order.as_ref().or(input.bit_order.as_ref())?;
    if endian.value() != "little" || order.value() != "lsb" {
        return None;
    }
    let syn::Type::Path(p) = &f.ty else {
        return None;
    };
    if p.qself.is_some() {
        return None;
    }
    let name = p.path.get_ident()?.to_string();
    let width = match name.as_str() {
        "bool" => 1,
        name => unsigned_width(name)?,
    };
    let bits = match f.bits.as_ref() {
        Some(crate::Num::LitInt(lit)) => lit.base10_parse::<usize>().ok()?,
        Some(crate::Num::TokenStream(_)) => return None,
        None if name == "bool" => return None,
        None => width,
    };
    (1..=width).contains(&bits).then(|| LsbRunField {
        bits,
        ty: f.ty.clone(),
        can_overflow: bits < width,
    })
}

/// What a run serves.
#[cfg(feature = "bits")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunUse {
    /// The assertion runs after the read, so the asserted field must be last.
    Read,
    /// The assertion runs before the write, so the asserted field must be first.
    Write,
}

fn has_assertion(f: &FieldData) -> bool {
    f.assert.is_some() || f.assert_eq.is_some()
}

/// Keep earlier writes (including leading padding) before the assertion,
/// and trailing read padding after it, even when one of those operations fails.
#[cfg(feature = "bits")]
fn split_before_assertion(f: &FieldData, run_use: RunUse, first: bool) -> bool {
    has_assertion(f)
        && match run_use {
            RunUse::Read => f.pad_bits_after.is_some(),
            RunUse::Write => !first || f.pad_bits_before.is_some(),
        }
}

/// Groups adjacent fields that a little-endian `Lsb0` run can serve, keyed
/// by the index the run starts at. A run holds whole bytes, at most 64 bits,
/// so that one read of a little-endian integer serves it; a run of more
/// fields that ends inside a byte gives up fields from its end until it
/// does not.
#[cfg(feature = "bits")]
pub(crate) fn plan_lsb_runs(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    use_id: bool,
    run_use: RunUse,
) -> std::collections::HashMap<usize, Vec<LsbRunField>> {
    let mut runs = std::collections::HashMap::new();
    let mut i = 0;
    while i < fields.len() {
        if i == 0 && use_id {
            i = 1;
            continue;
        }
        let mut run = Vec::new();
        let mut total = 0;
        for &f in &fields.fields[i..] {
            if split_before_assertion(f, run_use, run.is_empty()) {
                break;
            }
            // A plain integer uses write_bytes, whose handling of pending
            // bits differs from an explicit full-width Lsb0 bit write.
            if run_use == RunUse::Write && total % 8 != 0 && f.bits.is_none() {
                break;
            }
            let Some(field) = lsb_run_field(input, f) else {
                break;
            };
            if total + field.bits > u64::BITS as usize {
                break;
            }
            total += field.bits;
            run.push(field);
            if run_use == RunUse::Read && has_assertion(f) {
                break;
            }
        }
        while total % 8 != 0 {
            total -= run.pop().map_or(0, |field| field.bits);
        }
        if run.len() >= 2 {
            let len = run.len();
            runs.insert(i, run);
            i += len;
        } else {
            i += 1;
        }
    }
    runs
}

/// Groups adjacent run-eligible fields, keyed by the index the run starts at.
///
/// A run is capped at 64 bits, the width the reader returns, and must hold at
/// least two fields to be worth a batch.
#[cfg(feature = "bits")]
pub(crate) fn plan_bit_runs(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    use_id: bool,
    run_use: RunUse,
) -> std::collections::HashMap<usize, BitRun> {
    let mut runs = std::collections::HashMap::new();
    let mut i = 0;
    while i < fields.len() {
        // The first field can be the enum id storage, which is not a read at all.
        if i == 0 && use_id {
            i = 1;
            continue;
        }
        let mut run: BitRun = Vec::new();
        // Widths known here, plus a floor of one bit for each width that is not.
        // A run that still turns out too wide falls back to individual reads, see
        // `batch_condition`.
        let mut floor = 0usize;
        let mut j = i;
        let mut prior_read_can_fail = false;
        while j < fields.len() {
            let f = fields.fields[j];
            if split_before_assertion(f, run_use, run.is_empty()) {
                break;
            }
            // A batch reads the whole run before extracting any field. Keep an
            // asserted suffix out of a run when an earlier field can fail while
            // extracting, so that failure still precedes a short suffix read.
            if run_use == RunUse::Read && has_assertion(f) && prior_read_can_fail {
                break;
            }
            // Before asserted fields could start a run, their writes happened
            // before a later bit field's fallible conversion.
            if run_use == RunUse::Write && j > i && f.bit_field && has_assertion(fields.fields[i]) {
                break;
            }
            let Some(field) = run_field(input, f) else {
                break;
            };
            let bits = field.lit_span().unwrap_or_else(|| {
                let (before, after) = field.padding();
                before + 1 + after
            });
            if floor + bits > u64::BITS as usize {
                break;
            }
            floor += bits;
            if run_use == RunUse::Read {
                prior_read_can_fail |= match &field {
                    BitRunField::BitField { .. } => true,
                    BitRunField::Primitive { bits, ty, .. } => is_bool(ty) && *bits > 1,
                };
            }
            run.push(field);
            j += 1;
            if run_use == RunUse::Read && has_assertion(f) {
                break;
            }
        }
        // An asserted first field can make a run hit its 64-bit cap one field
        // sooner than the suffix run that existed before assertions could join.
        // Leave that field outside so planning the next iteration forms the
        // complete suffix batch.
        let next_hits_cap = fields
            .fields
            .get(j)
            .and_then(|next| run_field(input, next))
            .is_some_and(|next| floor + next.lit_span().unwrap_or(1) > u64::BITS as usize);
        if run_use == RunUse::Write && has_assertion(fields.fields[i]) && next_hits_cap {
            i += 1;
            continue;
        }
        // Only pack a run if at least one field needs bit-level handling.
        // The compiler checks trait-defined widths later in `batch_condition`.
        // A `bit_field` with padding is a run of its own: its type can only
        // join a run, and the padding goes with it. A primitive alone keeps
        // its own read and skip, which the bit reader does in fewer steps.
        let packed = run.iter().any(|f| !f.whole_width());
        let worth_a_read = run.len() >= 2
            || run.first().is_some_and(|f| {
                matches!(f, BitRunField::BitField { .. }) && f.padding() != (0, 0)
            });
        if worth_a_read && packed {
            let len = run.len();
            runs.insert(i, run);
            i += len;
        } else {
            i += 1;
        }
    }
    runs
}

pub(crate) enum ReadRun {
    #[cfg(feature = "bits")]
    Bits(BitRun),
    #[cfg(feature = "bits")]
    LsbBits(Vec<LsbRunField>),
    Bytes(ByteRun),
}

/// Adjacent integers decoded from one buffer. Each width is in bytes.
/// An absent `endian` means the target's native byte order.
pub(crate) struct ByteRun {
    pub(crate) endian: Option<syn::LitStr>,
    pub(crate) widths: Vec<usize>,
}

/// Limit the size of the stack buffer in the generated reader.
const BYTE_RUN_MAX_BYTES: usize = 64;

/// Infer the width from a bare integer name. The macro cannot resolve
/// aliases or tell whether a local type shadows that name.
fn integer_bytes(ty: &syn::Type) -> Option<usize> {
    let syn::Type::Path(p) = ty else { return None };
    if p.qself.is_some() {
        return None;
    }
    let bytes = match p.path.get_ident()?.to_string().as_str() {
        "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "u32" | "i32" => 4,
        "u64" | "i64" => 8,
        "u128" | "i128" => 16,
        _ => return None,
    };
    Some(bytes)
}

/// Return the field's byte width and effective byte order if it can join a run.
fn byte_run_field<'a>(
    input: &'a DekuData,
    f: &'a FieldData,
) -> Option<(usize, Option<&'a syn::LitStr>)> {
    // Only `endian`, `bit_order`, `update` and assertions are allowed.
    // Explicit `bits` or `bytes` widths require the field's own reader.
    if f.any_field_set_incompatible_with_byte_run() {
        return None;
    }
    // An unaligned Lsb0 read reverses the buffer. Reversing the entire
    // run would also reverse field order, so require a known Msb0 order.
    #[cfg(feature = "bits")]
    if let Some(order) = f.bit_order.as_ref().or(input.bit_order.as_ref())
        && order.value() != "msb"
    {
        return None;
    }
    let bytes = integer_bytes(&f.ty)?;
    let endian = f.endian.as_ref().or(input.endian.as_ref());
    // A run evaluates `endian` once. Allow paths such as `big`, `little`
    // and context variables. A call like `next_endian()` must run per field.
    if endian.is_some_and(|endian| endian.parse::<syn::Path>().is_err()) {
        return None;
    }
    Some((bytes, endian))
}

/// Plan bit runs first because they can include whole-byte fields.
/// Group the remaining eligible integers into byte runs.
pub(crate) fn plan_read_runs(
    input: &DekuData,
    fields: &Fields<&FieldData>,
    use_id: bool,
) -> std::collections::HashMap<usize, ReadRun> {
    let mut runs = std::collections::HashMap::new();
    #[cfg(feature = "bits")]
    for (start, run) in plan_bit_runs(input, fields, use_id, RunUse::Read) {
        runs.insert(start, ReadRun::Bits(run));
    }
    #[cfg(feature = "bits")]
    for (start, run) in plan_lsb_runs(input, fields, use_id, RunUse::Read) {
        runs.insert(start, ReadRun::LsbBits(run));
    }

    // Skip the enum id storage field when its value has already been read.
    let mut i = usize::from(use_id);
    while i < fields.len() {
        #[cfg(feature = "bits")]
        match runs.get(&i) {
            Some(ReadRun::Bits(run)) => {
                i += run.len();
                continue;
            }
            Some(ReadRun::LsbBits(run)) => {
                i += run.len();
                continue;
            }
            Some(ReadRun::Bytes(_)) | None => {}
        }
        let Some((first, endian)) = byte_run_field(input, fields.fields[i]) else {
            i += 1;
            continue;
        };
        let endian_value = endian.map(syn::LitStr::value);
        let mut total = first;
        let mut widths = vec![first];
        let mut j = i + 1;
        while j < fields.len() && !runs.contains_key(&j) && !has_assertion(fields.fields[j - 1]) {
            let Some((bytes, field_endian)) = byte_run_field(input, fields.fields[j]) else {
                break;
            };
            if field_endian.map(syn::LitStr::value) != endian_value
                || total + bytes > BYTE_RUN_MAX_BYTES
            {
                break;
            }
            total += bytes;
            widths.push(bytes);
            j += 1;
        }
        if widths.len() >= 2 {
            runs.insert(
                i,
                ReadRun::Bytes(ByteRun {
                    endian: endian.cloned(),
                    widths,
                }),
            );
        }
        i = j;
    }
    runs
}

#[cfg(test)]
#[cfg(feature = "bits")]
mod tests {
    use rstest::rstest;

    use crate::emit_deku_read;

    use super::*;

    /// The copies of the read body that the derived read of a type without a
    /// ctx holds: one in `from_reader_with_ctx`, and one in the closure of
    /// `from_bytes`.
    const READ_COPIES: usize = 2;

    /// Sorts a planner result into `(index of the first field, widths)` pairs.
    fn sorted(runs: std::collections::HashMap<usize, BitRun>) -> Vec<(usize, Vec<usize>)> {
        let mut runs: Vec<_> = runs
            .into_iter()
            .map(|(start, run)| {
                let widths = run
                    .iter()
                    // Every field these tests plan is a primitive, so each width
                    // is known here.
                    .map(|f| f.lit_bits().expect("a primitive width"))
                    .collect::<Vec<_>>();
                (start, widths)
            })
            .collect();
        runs.sort_by_key(|(start, _)| *start);
        runs
    }

    /// Every run the planner forms over a struct.
    fn plan(src: &str) -> Vec<(usize, Vec<usize>)> {
        plan_with_id(src, false)
    }

    /// As `plan`, with `use_id`: the first field is an enum's id storage, not a read.
    fn plan_with_id(src: &str, use_id: bool) -> Vec<(usize, Vec<usize>)> {
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let fields = data
            .data
            .as_ref()
            .take_struct()
            .expect("test input should be a struct");

        sorted(plan_bit_runs(&data, &fields, use_id, RunUse::Read))
    }

    /// The `whole_width` flag of every field of every run, keyed by start index.
    ///
    /// `plan` keeps only `bits`, which cannot show what a batched run carries into
    /// the emitters.
    fn plan_whole_width(src: &str) -> Vec<(usize, Vec<bool>)> {
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let fields = data
            .data
            .as_ref()
            .take_struct()
            .expect("test input should be a struct");

        let mut runs: Vec<_> = plan_bit_runs(&data, &fields, false, RunUse::Read)
            .into_iter()
            .map(|(start, run)| {
                (
                    start,
                    run.iter().map(|f| f.whole_width()).collect::<Vec<bool>>(),
                )
            })
            .collect();
        runs.sort_by_key(|(start, _)| *start);
        runs
    }

    /// Every run the planner forms over one variant of an enum.
    fn plan_variant(src: &str, variant: usize, use_id: bool) -> Vec<(usize, Vec<usize>)> {
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let variants = data
            .data
            .as_ref()
            .take_enum()
            .expect("test input should be an enum");
        let fields = variants[variant].fields.as_ref();

        sorted(plan_bit_runs(&data, &fields, use_id, RunUse::Read))
    }

    /// A struct of big-endian `u8` fields, one per `bits` width given.
    fn be_struct(widths: &[usize]) -> String {
        let fields: String = widths
            .iter()
            .enumerate()
            .map(|(i, w)| format!("#[deku(bits = {w})] f{i}: u8,"))
            .collect();
        format!(r#"#[deku(endian = "big")] struct Test {{ {fields} }}"#)
    }

    #[test]
    fn adjacent_fields_share_one_read() {
        assert_eq!(plan(&be_struct(&[2, 3, 3])), vec![(0, vec![2, 3, 3])]);
    }

    #[test]
    fn a_lone_field_is_not_a_run() {
        // One field costs the same read either way.
        assert_eq!(plan(&be_struct(&[5])), vec![]);
    }

    #[test]
    fn plain_fields_without_bits_are_their_full_width() {
        // A packed field opens the run, so the three plain ones join it at the
        // width of their type.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4)] p: u8,
            a: u8,
            b: u16,
            c: u32,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 8, 16, 32])]);
    }

    #[test]
    fn a_run_is_capped_at_64_bits_and_the_next_one_starts_there() {
        // 4 + 32 + 16 leaves 12 bits, which the fourth field cannot fill, so it
        // opens a second run with the packed field behind it.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4)] p: u8,
            a: u32,
            b: u16,
            c: u32,
            #[deku(bits = 4)] q: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 32, 16]), (3, vec![32, 4])]);

        // A field that does not fit closes the run rather than overflowing it.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4)] p: u8,
            a: u32,
            b: u32,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 32])]);
    }

    #[test]
    fn an_ineligible_field_splits_a_run_in_two() {
        let src = r#"
        #[deku(endian = "big")]
        struct Test {
            #[deku(bits = 2)] a: u8,
            #[deku(bits = 2)] b: u8,
            #[deku(endian = "little")] c: u16,
            #[deku(bits = 2)] d: u8,
            #[deku(bits = 2)] e: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2]), (3, vec![2, 2])]);
    }

    #[test]
    fn endianness_must_be_explicitly_big() {
        // Absent means the target's endianness, little on x86.
        assert_eq!(
            plan(r#"struct Test { #[deku(bits = 4)] a: u8, #[deku(bits = 4)] b: u8 }"#),
            vec![]
        );
        assert_eq!(
            plan(
                r#"#[deku(endian = "little")] struct Test {
                #[deku(bits = 4)] a: u8,
                #[deku(bits = 4)] b: u8,
            }"#
            ),
            vec![]
        );
        // A field-level attribute qualifies a field inside a little-endian struct.
        let src = r#"#[deku(endian = "little")] struct Test {
            #[deku(endian = "big", bits = 4)] a: u8,
            #[deku(endian = "big", bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);
    }

    #[test]
    fn bit_order_must_be_msb() {
        // `Msb0` is the default, so absent qualifies, and so does spelling it out.
        assert_eq!(plan(&be_struct(&[4, 4])), vec![(0, vec![4, 4])]);

        let src = r#"#[deku(endian = "big", bit_order = "msb")] struct Test {
            #[deku(bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);

        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bit_order = "msb", bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);

        // "lsb" does not.
        let src = r#"#[deku(endian = "big", bit_order = "lsb")] struct Test {
            #[deku(bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![]);

        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bit_order = "lsb", bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![]);
    }

    #[test]
    fn a_runtime_bit_order_does_not_batch() {
        // An `Order`-typed `ctx` parameter is forwarded as `bit_order`, so the
        // order is only known at run time and could be `Lsb0`.
        let src = r#"#[deku(endian = "big", ctx = "order: deku::ctx::Order")] struct Test {
            #[deku(bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![]);

        // A wildcard binds nothing, so there is no runtime order to honour.
        let src = r#"#[deku(endian = "big", ctx = "_: deku::ctx::Order")] struct Test {
            #[deku(bits = 4)] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);
    }

    #[test]
    fn an_explicit_bit_order_selects_the_other_overflow_wording() {
        // Both batch, but reach different write impls, so each needs its own wording.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4, bit_order = "msb")] ordered: u8,
            #[deku(bits = 4)] plain: u8,
        }"#;
        let data = DekuData::from_input(src.parse().unwrap()).unwrap();
        let fields = data.data.as_ref().take_struct().unwrap();
        let runs = plan_bit_runs(&data, &fields, false, RunUse::Read);
        let run = runs.get(&0).expect("both fields should batch");
        assert_eq!(
            run.iter()
                .map(|f| match f {
                    BitRunField::Primitive { ordered, .. } => *ordered,
                    BitRunField::BitField { .. } => unreachable!("no bit_field here"),
                })
                .collect::<Vec<_>>(),
            vec![true, false]
        );

        let emitted = emit_deku_read(&data).unwrap().to_string();
        assert_eq!(emitted.matches("read_bits_uint_msb0").count(), READ_COPIES);
    }

    #[test]
    fn a_bool_joins_a_run() {
        // Excluding bools would split a run wherever a flag sits.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 2)] a: u8,
            #[deku(bits = 1)] flag: bool,
            #[deku(bits = 5)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 1, 5])]);

        // Without `bits` a bool is a byte, as `impls::bool` reads it.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4)] a: u8,
            flag: bool,
            b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 8, 8])]);
    }

    #[test]
    fn the_rtp_header_batches_into_one_read() {
        // RFC 3550 fixed header: 9 fields, three of them flags.
        let src = r#"#[deku(endian = "big")] struct Rtp {
            #[deku(bits = 2)] version: u8,
            #[deku(bits = 1)] padding: bool,
            #[deku(bits = 1)] extension: bool,
            #[deku(bits = 4)] csrc_count: u8,
            #[deku(bits = 1)] marker: bool,
            #[deku(bits = 7)] payload_type: u8,
            sequence_number: u16,
            timestamp: u32,
            ssrc: u32,
        }"#;
        // The first eight sum to 64 bits; `ssrc` cannot fit. Two reads, not seven.
        assert_eq!(plan(src), vec![(0, vec![2, 1, 1, 4, 1, 7, 16, 32])]);
    }

    #[test]
    fn only_unsigned_primitives_and_bool_qualify() {
        // A packed `u8` either side, so only the type under test can break the run.
        for ty in ["i8", "i16", "f32", "MyEnum", "Vec<u8>", "[u8; 2]"] {
            let src = format!(
                r#"#[deku(endian = "big")] struct Test {{
                #[deku(bits = 4)] a: u8,
                b: {ty},
                #[deku(bits = 4)] c: u8,
            }}"#
            );
            assert_eq!(plan(&src), vec![], "{ty} must not form a run");
        }
    }

    #[test]
    fn literal_bit_padding_joins_the_run_with_its_field() {
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(pad_bits_before = "5", bits = 3)] a: u8,
            #[deku(bits = 4, pad_bits_after = "2")] b: u8,
            #[deku(bits = 2)] c: u8,
        }"#;
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let fields = data.data.as_ref().take_struct().expect("a struct");
        let runs = plan_bit_runs(&data, &fields, false, RunUse::Read);
        let spans: Vec<Option<usize>> = runs[&0].iter().map(BitRunField::lit_span).collect();
        assert_eq!(spans, vec![Some(8), Some(6), Some(2)]);
    }

    #[rstest]
    #[case::under_a_byte_before("pad_bits_before = \"7\"", vec![(0, vec![4, 4, 4])])]
    #[case::under_a_byte_after("pad_bits_after = \"7\"", vec![(0, vec![4, 4, 4])])]
    #[case::a_byte_before("pad_bits_before = \"8\"", vec![(0, vec![4, 4])])]
    #[case::a_byte_after("pad_bits_after = \"8\"", vec![(0, vec![4, 4])])]
    fn a_byte_of_padding_keeps_its_field_out(
        #[case] padding: &str,
        #[case] expected: Vec<(usize, Vec<usize>)>,
    ) {
        let src = format!(
            r#"#[deku(endian = "big")] struct Test {{
                #[deku(bits = 4)] a: u8,
                #[deku(bits = 4)] b: u8,
                #[deku(bits = 4, {padding})] c: u8,
            }}"#
        );
        assert_eq!(plan(&src), expected);
    }

    #[test]
    fn bits_must_be_a_literal_and_fit_the_type() {
        // A non-literal width is not known at expansion time.
        let src = r#"#[deku(endian = "big", ctx = "n: usize")] struct Test {
            #[deku(bits = "n")] a: u8,
            #[deku(bits = "n")] b: u8,
        }"#;
        assert_eq!(plan(src), vec![]);

        // Wider than its container.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 9)] a: u8,
            #[deku(bits = 2)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![]);
    }

    #[test]
    fn an_asserted_field_ends_a_read_run_and_starts_a_write_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4)] a: u8,
            #[deku(bits = 4, assert = "*b < 9")] b: u8,
            #[deku(bits = 4)] c: u8,
            #[deku(bits = 4)] d: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4]), (2, vec![4, 4])]);

        let data = DekuData::from_input(src.parse().unwrap()).unwrap();
        let fields = data.data.as_ref().take_struct().unwrap();
        let runs = sorted(plan_bit_runs(&data, &fields, false, RunUse::Write));
        assert_eq!(runs, vec![(1, vec![4, 4, 4])]);
    }

    /// Every attribute that must keep a field out of a run. Two fields that would
    /// otherwise batch, with the attribute on the first.
    #[rstest]
    #[case::bytes("bytes = 1")]
    #[case::pad_bytes_before("pad_bytes_before = \"1\"")]
    #[case::pad_bits_before_of_run_time("pad_bits_before = \"n\"")]
    #[case::pad_bits_after_of_run_time("pad_bits_after = \"n\"")]
    #[case::pad_bytes_after("pad_bytes_after = \"1\"")]
    #[case::cond("cond = \"true\"")]
    #[case::assert_of_an_offset("assert = \"deku::bit_offset == 0\"")]
    #[case::map("map = \"|v: u8| -> Result<_, DekuError> { Ok(v) }\"")]
    #[case::reader("reader = \"read_it()\"")]
    #[case::writer("writer = \"write_it()\"")]
    #[case::skip_with_default("skip, default = \"0\"")]
    #[case::temp("temp")]
    #[case::seek_rewind("seek_rewind")]
    #[case::seek_from_current("seek_from_current = \"1\"")]
    #[case::seek_from_end("seek_from_end = \"0\"")]
    #[case::seek_from_start("seek_from_start = \"0\"")]
    #[case::magic("magic = b\"\\x01\"")]
    fn a_disqualifying_attribute_keeps_a_field_out_of_a_run(#[case] attr: &str) {
        // `b` is packed, so the run would form if `a` still qualified. `a` takes no
        // `bits` of its own, since `bytes` conflicts with it.
        let src = format!(
            r#"#[deku(endian = "big")] struct Test {{
            #[deku({attr})] a: u8,
            #[deku(bits = 4)] b: u8,
        }}"#
        );
        assert_eq!(
            plan(&src),
            vec![],
            "`{attr}` must keep the field out of a run"
        );
        // The same two fields batch without it, so the attribute is what stopped it.
        let src = r#"#[deku(endian = "big")] struct Test {
            a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![8, 4])]);
    }

    #[test]
    fn the_id_storage_field_is_never_part_of_a_run() {
        // The id has already been read, so it cannot join the run behind it.
        let src = &be_struct(&[2, 3, 3]);
        assert_eq!(plan_with_id(src, false), vec![(0, vec![2, 3, 3])]);
        assert_eq!(plan_with_id(src, true), vec![(1, vec![3, 3])]);

        // One field left behind the id is no run.
        let src = &be_struct(&[2, 6]);
        assert_eq!(plan_with_id(src, true), vec![]);
    }

    #[test]
    fn a_run_forms_inside_an_enum_variant() {
        let src = r#"
        #[deku(id_type = "u8", endian = "big")]
        enum Test {
            #[deku(id = 1)]
            Named {
                #[deku(bits = 2)] a: u8,
                #[deku(bits = 6)] b: u8,
            },
            #[deku(id = 2)]
            Unnamed(#[deku(bits = 4)] u8, #[deku(bits = 4)] u8),
        }"#;
        assert_eq!(plan_variant(src, 0, false), vec![(0, vec![2, 6])]);
        // Unnamed fields take a different ident path but plan the same.
        assert_eq!(plan_variant(src, 1, false), vec![(0, vec![4, 4])]);
    }

    #[test]
    fn a_run_forms_in_a_tuple_struct() {
        let src = r#"#[deku(endian = "big")] struct Test(
            #[deku(bits = 3)] u8,
            #[deku(bits = 5)] u8,
        );"#;
        assert_eq!(plan(src), vec![(0, vec![3, 5])]);
    }

    #[test]
    fn update_does_not_keep_a_field_out_of_a_run() {
        // `update` feeds only `DekuUpdate`, so it cannot change the read or write.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 4, update = "0")] a: u8,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);
    }

    #[test]
    fn the_emitted_read_makes_one_call_for_the_whole_run() {
        // What round-trip tests cannot show: three fields, one call.
        let data = DekuData::from_input(be_struct(&[2, 3, 3]).parse().unwrap()).unwrap();
        let emitted = emit_deku_read(&data).unwrap().to_string();
        assert_eq!(emitted.matches("read_bits_uint_msb0").count(), READ_COPIES);

        // And without a run, one call per field.
        let src = r#"#[deku(endian = "little")] struct Test {
            #[deku(bits = 2)] a: u8,
            #[deku(bits = 3)] b: u8,
            #[deku(bits = 3)] c: u8,
        }"#;
        let data = DekuData::from_input(src.parse().unwrap()).unwrap();
        let emitted = emit_deku_read(&data).unwrap().to_string();
        assert_eq!(emitted.matches("read_bits_uint_msb0").count(), 0);
    }

    /// `whole_width` marks a field that takes its type's full width, which is the
    /// one signal the packed test reads.
    #[test]
    fn whole_width_marks_a_field_that_fills_its_type() {
        let src = r#"#[deku(endian = "big")]
        struct Test {
            #[deku(bits = 4)]
            narrowed: u8,
            plain: u8,
            #[deku(bits = 8)]
            spelled_out: u8,
            #[deku(bits = 15)]
            narrowed_wide: u16,
            wide: u16,
            #[deku(bits = 1)] flag: bool,
            byte_flag: bool,
        }"#;
        let data = DekuData::from_input(src.parse().unwrap()).unwrap();
        let fields = data.data.as_ref().take_struct().unwrap();
        let whole: Vec<bool> = fields
            .fields
            .iter()
            .map(|f| {
                run_field(&data, f)
                    .expect("every field should qualify for a run")
                    .whole_width()
            })
            .collect();
        // `bits` equal to the width is whole, as is its absence. A narrowed field
        // is not, and a bool is a byte unless `bits` narrows it.
        assert_eq!(
            whole,
            vec![false, true, true, false, true, false, true],
            "narrowed, plain, spelled_out, narrowed_wide, wide, flag, byte_flag"
        );
    }

    /// The regression #677 introduced: a struct of plain bytes holds no bit field,
    /// so sending it through the bit reader costs a shift and a mask per field and
    /// buys nothing. Such a run must stay on the byte path.
    #[test]
    fn a_run_of_only_whole_width_fields_does_not_batch() {
        // `vec![]` alone would also hold if a field were ineligible for some other
        // reason, so check that every field qualifies and is whole. Then the
        // whole-width rule is the only thing left that can reject the run.
        fn every_field_is_whole_and_eligible(src: &str) {
            let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
            let fields = data.data.as_ref().take_struct().unwrap();
            for (i, f) in fields.fields.iter().enumerate() {
                let field = run_field(&data, f).unwrap_or_else(|| {
                    panic!("field {i} should qualify, leaving only the whole-width rule")
                });
                assert!(field.whole_width(), "field {i} should be whole-width");
            }
            assert_eq!(plan(src), vec![], "a whole-width run must not batch");
        }

        // Plain `u8` fields, the shape a byte-aligned header takes.
        every_field_is_whole_and_eligible(
            r#"#[deku(endian = "big")] struct Test { a: u8, b: u8, c: u8, d: u8 }"#,
        );

        // Mixed widths, still every field whole.
        every_field_is_whole_and_eligible(
            r#"#[deku(endian = "big")] struct Test { a: u8, b: u16, c: u32 }"#,
        );

        // `bits` that merely restates the width is still whole.
        every_field_is_whole_and_eligible(
            r#"#[deku(endian = "big")]
            struct Test {
                #[deku(bits = 8)]
                a: u8,
                #[deku(bits = 16)]
                b: u16,
            }"#,
        );

        // Byte-wide bools included, since `impls::bool` reads one as a byte.
        every_field_is_whole_and_eligible(
            r#"#[deku(endian = "big")] struct Test { a: bool, b: bool, c: u8 }"#,
        );

        // No emitted call either, so the byte path really serves them.
        let data = DekuData::from_input(
            r#"#[deku(endian = "big")] struct Test { a: u8, b: u8, c: u8 }"#
                .parse()
                .unwrap(),
        )
        .unwrap();
        let emitted = emit_deku_read(&data).unwrap().to_string();
        assert_eq!(emitted.matches("read_bits_uint_msb0").count(), 0);
    }

    /// One packed field is enough to earn the batch, wherever it sits, since the
    /// whole run then needs the bit reader anyway.
    #[test]
    fn one_packed_field_makes_a_whole_width_run_batch() {
        // At the front, in the middle, and at the back. Each run carries the flag
        // per field, which is what the emitters read, so assert those too.
        let src = r#"#[deku(endian = "big")]
        struct Test {
            #[deku(bits = 4)]
            p: u8,
            a: u8,
            b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 8, 8])]);
        assert_eq!(plan_whole_width(src), vec![(0, vec![false, true, true])]);

        let src = r#"#[deku(endian = "big")]
        struct Test {
            a: u8,
            #[deku(bits = 4)]
            p: u8,
            b: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![8, 4, 8])]);
        assert_eq!(plan_whole_width(src), vec![(0, vec![true, false, true])]);

        let src = r#"#[deku(endian = "big")]
        struct Test {
            a: u8,
            b: u8,
            #[deku(bits = 4)]
            p: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![8, 8, 4])]);
        assert_eq!(plan_whole_width(src), vec![(0, vec![true, true, false])]);

        // A one-bit bool is packed too, so it earns the batch on its own.
        let src = r#"#[deku(endian = "big")]
        struct Test {
            #[deku(bits = 1)]
            flag: bool,
            a: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![1, 8])]);
        assert_eq!(plan_whole_width(src), vec![(0, vec![false, true])]);
    }

    /// The packed test applies per run, not per struct, so a whole-width stretch
    /// beside a packed one keeps the byte path.
    #[test]
    fn a_whole_width_stretch_beside_a_packed_run_stays_unbatched() {
        // The little-endian field splits the struct in two. Only the packed half
        // batches; the plain half keeps a read per field.
        let src = r#"#[deku(endian = "big")]
        struct Test {
            a: u8,
            b: u8,
            #[deku(endian = "little")]
            split: u16,
            #[deku(bits = 4)]
            c: u8,
            #[deku(bits = 4)]
            d: u8,
        }"#;
        assert_eq!(plan(src), vec![(3, vec![4, 4])]);
        // `a` and `b` are eligible and whole, so only the rule kept them out.
        let data = DekuData::from_input(src.parse().unwrap()).unwrap();
        let fields = data.data.as_ref().take_struct().unwrap();
        for field in fields.fields.iter().take(2) {
            assert!(
                run_field(&data, field)
                    .expect("the plain half should still be eligible")
                    .whole_width()
            );
        }
        assert_eq!(plan_whole_width(src), vec![(3, vec![false, false])]);

        // And the other way round, so the order does not matter.
        let src = r#"#[deku(endian = "big")]
        struct Test {
            #[deku(bits = 4)]
            a: u8,
            #[deku(bits = 4)]
            b: u8,
            #[deku(endian = "little")]
            split: u16,
            c: u8,
            d: u8,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![4, 4])]);
        assert_eq!(plan_whole_width(src), vec![(0, vec![false, false])]);
    }

    /// Rejecting a whole-width run advances one field, so the planner retries from
    /// the second and can still reach a packed field the 64-bit cap had cut off.
    #[test]
    fn a_rejected_whole_width_run_retries_from_its_second_field() {
        // 32 + 32 fills the cap, so `p` falls outside the first run, which is then
        // whole-width and rejected. From `b` the cap leaves room for `p`, and that
        // run is packed, so `a` alone keeps the byte path.
        let src = r#"#[deku(endian = "big")]
         struct Test {
            a: u32,
            b: u32,
            #[deku(bits = 4)] p: u8,
        }"#;
        assert_eq!(plan(src), vec![(1, vec![32, 4])]);
        // The run that survives is the mixed one: a whole `u32` and packed `p`.
        assert_eq!(plan_whole_width(src), vec![(1, vec![true, false])]);

        // A third `u32` pushes the packed run one field further along: the retry
        // walks one field at a time until `p` fits, so `a` and `b` are left behind.
        let src = r#"#[deku(endian = "big")]
        struct Test {
            a: u32,
            b: u32,
            c: u32,
            #[deku(bits = 4)]
            p: u8,
        }"#;
        assert_eq!(plan(src), vec![(2, vec![32, 4])]);
        assert_eq!(plan_whole_width(src), vec![(2, vec![true, false])]);
    }

    /// A variant's first field can hold the id an `id_pat` matched, which the enum
    /// has already read. The whole-width rule judges what is left, so the first
    /// field must not count towards the packed test.
    ///
    /// Only an enum variant reaches this: `emit_field_reads` passes `use_id: false`
    /// for every struct.
    #[test]
    fn the_id_storage_field_is_left_out_of_the_packed_test() {
        // The id storage takes no attributes of its own, so it is always whole-width.
        // Behind it sit two more whole-width fields, and the run must not form.
        let src = r#"
        #[deku(id_type = "u8", endian = "big")]
        enum Test {
            #[deku(id_pat = "_")]
            CatchAll {
                captured_id: u8,
                a: u8,
                b: u8,
            },
        }"#;
        assert_eq!(plan_variant(src, 0, true), vec![]);
        // Nor without the id: every field fills its type either way.
        assert_eq!(plan_variant(src, 0, false), vec![]);

        // A packed field of the variant's own earns the batch behind the id. The id
        // is left out, so the run starts at field 1 and is two fields wide, not the
        // three it would cover if the id counted.
        let src = r#"
        #[deku(id_type = "u8", endian = "big")]
        enum Test {
            #[deku(id_pat = "_")]
            CatchAll {
                captured_id: u8,
                #[deku(bits = 4)] a: u8,
                b: u8,
            },
        }"#;
        assert_eq!(plan_variant(src, 0, true), vec![(1, vec![4, 8])]);
        // Without the id the same fields batch from 0, which is the contrast.
        assert_eq!(plan_variant(src, 0, false), vec![(0, vec![8, 4, 8])]);
    }

    /// As `plan`, with `None` for a `bit_field`, whose width only the trait knows.
    fn plan_bit_fields(src: &str) -> Vec<(usize, Vec<Option<usize>>)> {
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let fields = data
            .data
            .as_ref()
            .take_struct()
            .expect("test input should be a struct");

        let mut runs: Vec<_> = plan_bit_runs(&data, &fields, false, RunUse::Read)
            .into_iter()
            .map(|(start, run)| (start, run.iter().map(|f| f.lit_bits()).collect()))
            .collect();
        runs.sort_by_key(|(start, _)| *start);
        runs
    }

    #[test]
    fn a_bit_field_joins_a_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 3)] a: u8,
            #[deku(bit_field)] flag: Flag,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(
            plan_bit_fields(src),
            vec![(0, vec![Some(3), None, Some(4)])]
        );

        // Without the attribute the same type splits the run, as any other type does.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 3)] a: u8,
            flag: Flag,
            #[deku(bits = 4)] b: u8,
        }"#;
        assert_eq!(plan_bit_fields(src), vec![]);
    }

    #[rstest]
    #[case::implicit_endian(
        r#"struct Test { #[deku(bits = 4)] a: u8, #[deku(bit_field)] f: Flag }"#
    )]
    #[case::little_endian(
        r#"#[deku(endian = "little")] struct Test { #[deku(bits = 4)] a: u8, #[deku(bit_field)] f: Flag }"#
    )]
    #[case::lsb(
        r#"#[deku(endian = "big", bit_order = "lsb")] struct Test { #[deku(bits = 4)] a: u8, #[deku(bit_field)] f: Flag }"#
    )]
    #[case::other_attribute(
        r#"#[deku(endian = "big")] struct Test { #[deku(bits = 4)] a: u8, #[deku(bit_field, seek_from_current = "0")] f: Flag }"#
    )]
    fn a_bit_field_follows_the_rules_of_any_run_field(#[case] src: &str) {
        assert_eq!(plan_bit_fields(src), vec![]);
    }

    #[test]
    fn an_unknown_width_counts_one_bit_when_grouping() {
        // 40 + 23 + at least 1 fills the 64 bits, so the last field starts no run
        // of its own: alone it is not one.
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bits = 40)] a: u64,
            #[deku(bits = 23)] b: u32,
            #[deku(bit_field)] flag: Flag,
            #[deku(bits = 1)] c: u8,
        }"#;
        assert_eq!(
            plan_bit_fields(src),
            vec![(0, vec![Some(40), Some(23), None])]
        );
    }

    #[test]
    fn a_run_of_bit_fields_beside_whole_bytes_is_left_to_the_batch_condition() {
        // Whether this is a stretch of bytes depends on the trait width, so the
        // planner keeps the run and `batch_condition` decides.
        let src = r#"#[deku(endian = "big")] struct Test {
            a: u8,
            #[deku(bit_field)] kind: Kind,
            b: u8,
        }"#;
        assert_eq!(
            plan_bit_fields(src),
            vec![(0, vec![Some(8), None, Some(8)])]
        );
    }

    #[test]
    fn the_batch_condition_applies_the_byte_path_rule_without_a_packed_primitive() {
        // The trait width tested for whole bytes, as `batch_condition` spells it.
        const BYTE_PATH_RULE: &str = "DekuBitField > :: BITS % 8 != 0";
        let emitted = |src: &str| {
            let data = DekuData::from_input(src.parse().unwrap()).unwrap();
            let read = emit_deku_read(&data).unwrap().to_string();
            let write = crate::macros::deku_write::emit_deku_write(&data)
                .unwrap()
                .to_string();
            (read, write)
        };

        // Only whole bytes besides the trait width: the rule hangs on it.
        let (read, write) = emitted(
            r#"#[deku(endian = "big")] struct Test { a: u8, #[deku(bit_field)] kind: Kind, b: u8 }"#,
        );
        for (code, copies) in [(&read, READ_COPIES), (&write, 1)] {
            assert_eq!(code.matches("if const").count(), copies);
            assert!(
                code.contains(BYTE_PATH_RULE),
                "expected the byte-path rule in {code}"
            );
        }

        // A packed primitive settles it here, so the condition is only the fit.
        let (read, write) = emitted(
            r#"#[deku(endian = "big")] struct Test { #[deku(bits = 4)] a: u8, #[deku(bit_field)] kind: Kind, #[deku(bits = 4)] b: u8 }"#,
        );
        for (code, copies) in [(&read, READ_COPIES), (&write, 1)] {
            assert_eq!(code.matches("if const").count(), copies);
            assert!(
                !code.contains(BYTE_PATH_RULE),
                "unexpected byte-path rule in {code}"
            );
        }

        // And a run of primitives alone needs no condition at all.
        let (read, write) = emitted(&be_struct(&[2, 3, 3]));
        for code in [&read, &write] {
            assert_eq!(code.matches("if const").count(), 0);
        }
    }
}

#[cfg(test)]
mod byte_run_tests {
    use rstest::rstest;

    use super::*;

    /// Every byte run the planner forms over a struct, by its start and the
    /// width in bytes of each field.
    fn plan(src: &str) -> Vec<(usize, Vec<usize>)> {
        let data = DekuData::from_input(src.parse().unwrap()).expect("input should parse");
        let fields = data
            .data
            .as_ref()
            .take_struct()
            .expect("test input should be a struct");
        let mut runs = Vec::new();
        for (start, run) in plan_read_runs(&data, &fields, false) {
            match run {
                ReadRun::Bytes(run) => runs.push((start, run.widths)),
                #[cfg(feature = "bits")]
                ReadRun::Bits(_) | ReadRun::LsbBits(_) => {}
            }
        }
        runs.sort();
        runs
    }

    #[test]
    fn adjacent_integers_share_one_read() {
        let src =
            r#"#[deku(endian = "big")] struct Test { a: u8, b: i16, c: u32, d: u64, e: u128 }"#;
        assert_eq!(plan(src), vec![(0, vec![1, 2, 4, 8, 16])]);
    }

    #[test]
    fn a_lone_integer_is_not_a_run() {
        let src = r#"#[deku(endian = "big")] struct Test { a: u32, b: [u8; 4], c: u16 }"#;
        assert_eq!(plan(src), vec![]);
    }

    #[rstest]
    #[case::assert_of_an_offset("assert = \"deku::byte_offset == 0\"")]
    #[case::reader("reader = \"read_it()\"")]
    #[case::writer("writer = \"write_it()\"")]
    #[case::map("map = \"|v: u16| -> Result<_, DekuError> { Ok(v) }\"")]
    #[case::ctx("ctx = \"order\"")]
    #[case::skip("skip")]
    #[case::cond("cond = \"true\"")]
    #[case::temp("temp")]
    #[case::bytes("bytes = 2")]
    #[case::pad_bytes_before("pad_bytes_before = \"1\"")]
    #[case::pad_bytes_after("pad_bytes_after = \"1\"")]
    #[case::seek_rewind("seek_rewind")]
    #[case::seek_from_current("seek_from_current = \"1\"")]
    #[case::seek_from_end("seek_from_end = \"0\"")]
    #[case::seek_from_start("seek_from_start = \"0\"")]
    #[case::magic("magic = b\"\\x01\"")]
    fn a_disqualifying_attribute_splits_byte_runs(#[case] attr: &str) {
        assert_splits_byte_runs(attr);
    }

    #[cfg(feature = "bits")]
    #[rstest]
    #[case::bits("bits = 16")]
    #[case::pad_bits_before("pad_bits_before = \"1\"")]
    #[case::pad_bits_after("pad_bits_after = \"1\"")]
    fn a_bit_attribute_splits_byte_runs(#[case] attr: &str) {
        assert_splits_byte_runs(attr);
    }

    fn assert_splits_byte_runs(attr: &str) {
        let src = format!(
            r#"struct Test {{
                a: u16, b: u16,
                #[deku({attr})] c: u16,
                d: u16, e: u16,
            }}"#
        );
        assert_eq!(plan(&src), vec![(0, vec![2, 2]), (3, vec![2, 2])]);
    }

    #[test]
    fn update_does_not_split_a_byte_run() {
        let src = r#"struct Test {
            a: u16,
            #[deku(update = "1u16")] b: u16,
            c: u16,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2, 2])]);
    }

    #[test]
    fn a_field_of_another_type_or_attribute_splits_the_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            a: u16,
            b: u16,
            c: Other,
            d: u16,
            #[deku(seek_from_current = "0")] e: u16,
            f: u16,
            g: u16,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2]), (5, vec![2, 2])]);
    }

    #[test]
    fn an_asserted_field_ends_the_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            a: u16,
            #[deku(assert = "*b < 10")] b: u16,
            c: u16,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2])]);
    }

    #[test]
    fn a_field_of_another_endian_splits_the_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            a: u16,
            b: u16,
            #[deku(endian = "little")] c: u16,
            #[deku(endian = "little")] d: u16,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2]), (2, vec![2, 2])]);
    }

    #[rstest]
    #[case::ctx_parameter("endian")]
    #[case::constant("Self::ENDIAN")]
    fn an_endian_path_batches(#[case] endian: &str) {
        let src = format!(r#"#[deku(endian = "{endian}")] struct Test {{ a: u16, b: u16 }}"#);
        assert_eq!(plan(&src), vec![(0, vec![2, 2])]);
    }

    #[rstest]
    #[case::call("next_endian()")]
    #[case::reads_a_field("if *a == 0 { Endian::Big } else { Endian::Little }")]
    fn an_endian_expression_is_no_byte_run(#[case] endian: &str) {
        let src = format!(r#"#[deku(endian = "{endian}")] struct Test {{ a: u16, b: u16 }}"#);
        assert_eq!(plan(&src), vec![]);
    }

    #[test]
    fn a_run_is_capped_and_the_next_one_starts_there() {
        let src = r#"struct Test { a: u128, b: u128, c: u128, d: u128, e: u64, f: u64 }"#;
        assert_eq!(plan(src), vec![(0, vec![16, 16, 16, 16]), (4, vec![8, 8])]);
    }

    #[test]
    fn a_field_with_a_width_is_no_byte_run() {
        let src = r#"#[deku(endian = "big")] struct Test {
            #[deku(bytes = 2)] a: u32,
            #[deku(bytes = 2)] b: u32,
        }"#;
        assert_eq!(plan(src), vec![]);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn an_lsb_order_is_no_byte_run() {
        let src = r#"#[deku(endian = "little", bit_order = "lsb")] struct Test { a: u32, b: u32 }"#;
        assert_eq!(plan(src), vec![]);
    }

    #[cfg(feature = "bits")]
    #[test]
    fn fields_a_bit_run_takes_are_left_to_it() {
        let src = r#"#[deku(endian = "big")] struct Test {
            a: i16, b: i16,
            c: u16, #[deku(bits = 4)] d: u8,
            e: i16, f: i16,
        }"#;
        assert_eq!(plan(src), vec![(0, vec![2, 2]), (4, vec![2, 2])]);
    }
}

#[cfg(test)]
#[cfg(feature = "bits")]
mod const_id_tests {
    use super::*;

    fn id_bits(src: &str) -> Option<usize> {
        const_id_bits(&DekuData::from_input(src.parse().unwrap()).expect("input should parse"))
    }

    #[test]
    fn a_literal_big_endian_id_reads_as_a_constant() {
        let src =
            r#"#[deku(id_type = "u8", bits = 5, endian = "big")] enum T { #[deku(id = 1)] A }"#;
        assert_eq!(id_bits(src), Some(5));
        let src = r#"#[deku(id_type = "u16", bits = 12, id_endian = "big")] enum T { #[deku(id = 1)] A }"#;
        assert_eq!(id_bits(src), Some(12));
    }

    #[test]
    fn any_other_id_keeps_its_own_read() {
        for src in [
            r#"#[deku(id_type = "u8", bits = 5)] enum T { #[deku(id = 1)] A }"#,
            r#"#[deku(id_type = "u8", bits = 5, endian = "little")] enum T { #[deku(id = 1)] A }"#,
            r#"#[deku(id_type = "u8", bits = 5, endian = "e", ctx = "e: deku::ctx::Endian")] enum T { #[deku(id = 1)] A }"#,
            r#"#[deku(id_type = "u8", bits = 5, endian = "big", bit_order = "lsb")] enum T { #[deku(id = 1)] A }"#,
            r#"#[deku(id_type = "i8", bits = 5, endian = "big")] enum T { #[deku(id = 1)] A }"#,
            r#"#[deku(id_type = "u8", endian = "big")] enum T { #[deku(id = 1)] A }"#,
        ] {
            assert_eq!(id_bits(src), None, "{src}");
        }
    }
}
