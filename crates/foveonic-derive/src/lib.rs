//! Enumerates parameter fields and registered operation variants for the processor.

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
/// The processor supplies the action and the remaining unregistered arms.
#[proc_macro_derive(Operations, attributes(node))]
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
    for variant in data
        .variants
        .iter()
        .filter(|v| v.attrs.iter().any(|a| a.path().is_ident("node")))
    {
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
            (|$p:ident, $kind:ident| $body:expr, match ($op:expr) { $($remaining:tt)* } $(,)?) => {
                match $op {
                    #($crate::graph::#name::#variants($p) => {
                        let $kind = stringify!(#variants);
                        $body
                    },)*
                    $($remaining)*
                }
            };
        }
        pub(crate) use on_nodes;
    }
    .into()
}
