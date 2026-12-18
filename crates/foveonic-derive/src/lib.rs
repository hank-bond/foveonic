//! Generates a visit to every parameter field so new fields participate in keys and storage accounting.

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
