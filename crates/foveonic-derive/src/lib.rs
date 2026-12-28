//! Derives recipe inputs, parameter field visits and registered operation variants.

use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, Data, DeriveInput, Error};

#[proc_macro_derive(NodeParameters)]
pub fn node_parameters(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = input.ident;
    let Data::Struct(data) = input.data else {
        return Error::new_spanned(name, "NodeParameters requires a struct")
            .into_compile_error()
            .into();
    };
    let fields = data.fields.members();
    let (impl_generics, ty_generics, bounds) = input.generics.split_for_impl();
    quote! {
        impl #impl_generics crate::recipe::NodeParameters for #name #ty_generics #bounds {
            fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
                #(crate::recipe::NodeParameters::visit(&self.#fields, visitor);)*
            }
        }
    }
    .into()
}

/// Generate the conversions and the registered arms of each exhaustive match.
/// Every operation stores exactly one prepared node.
#[proc_macro_derive(Operations)]
pub fn operations(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = input.ident;
    let Data::Enum(data) = input.data else {
        return Error::new_spanned(name, "Operations requires an enum")
            .into_compile_error()
            .into();
    };
    let mut variants = Vec::new();
    let mut types = Vec::new();
    for variant in data.variants.iter() {
        let field = match &variant.fields {
            syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => &fields.unnamed[0],
            _ => {
                return Error::new_spanned(variant, "expected one prepared node")
                    .into_compile_error()
                    .into()
            }
        };
        variants.push(&variant.ident);
        types.push(&field.ty);
    }
    quote! {
        #(impl From<#types> for #name {
            fn from(prepared: #types) -> Self { Self::#variants(prepared) }
        })*
        macro_rules! on_nodes {
            ($op:expr, |$p:ident, $kind:ident| $body:expr) => {
                match $op {
                    #($crate::graph::#name::#variants($p) => {
                        let $kind = stringify!(#variants);
                        $body
                    },)*
                }
            };
        }
        pub(crate) use on_nodes;
    }
    .into()
}

/// Bind each marked recipe field to its saved ID and typed reader. A range
/// on a field also supplies the check for an already deserialized recipe.
#[proc_macro_derive(ControlInputs, attributes(control, control_prefix))]
pub fn control_inputs(input: TokenStream) -> TokenStream {
    let item = parse_macro_input!(input as DeriveInput);
    expand_inputs(item).unwrap_or_else(|e| e.into_compile_error().into())
}

fn expand_inputs(item: DeriveInput) -> syn::Result<TokenStream> {
    let name = item.ident;
    let Data::Struct(data) = item.data else {
        return Err(Error::new_spanned(name, "expected a recipe struct"));
    };
    let prefix = item
        .attrs
        .iter()
        .find(|a| a.path().is_ident("control_prefix"))
        .map(|a| a.parse_args::<syn::LitStr>())
        .transpose()?
        .map(|s| s.value())
        .unwrap_or_default();
    let mut inputs = Vec::new();
    let mut checks = Vec::new();
    for field in data.fields {
        let Some(attr) = field.attrs.iter().find(|a| a.path().is_ident("control")) else {
            continue;
        };
        let Some(member) = field.ident else {
            return Err(Error::new_spanned(attr, "expected a named field"));
        };
        let key = quote::format_ident!("{}", member.to_string().to_uppercase());
        let id = format!("{prefix}/{member}");
        let ty = field.ty;
        let (domain, value) = if matches!(attr.meta, syn::Meta::Path(_)) {
            (quote!(()), quote!(()))
        } else {
            let range = attr.parse_args::<syn::Expr>()?;
            checks.push(quote!(Self::#key.domain.contains(&self.#member)));
            (quote!(std::ops::RangeInclusive<#ty>), quote!(#range))
        };
        inputs.push(quote! {
            pub const #key: crate::render::controls::Input<Self, #ty, #domain> =
                crate::render::controls::Input { id: #id, get: |s| s.#member, domain: #value };
        });
    }
    let validate = if checks.is_empty() {
        None
    } else {
        Some(quote! {
            pub(crate) fn controls_in_range(&self) -> bool { #(#checks)&&* }
        })
    };
    Ok(quote! { impl #name { pub const CONTROL_PREFIX: &'static str = #prefix; #(#inputs)* #validate } }.into())
}
