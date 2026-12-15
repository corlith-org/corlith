//! `#[corlith_db::test]`: a database test that runs against whichever backend
//! `TEST_DATABASE_URL` selects (Postgres, MySQL, MariaDB or SQLite).
//!
//! ```ignore
//! #[corlith_db::test]
//! async fn stores_things(db: corlith_db::Db) {
//!     // `db` is connected to a fresh, empty database that is dropped afterwards.
//! }
//! ```
//!
//! The attribute takes no arguments. The function must be `async`, take exactly one
//! argument (the [`Db`]) and return `()`. The expansion is a plain `#[test]` that hands the
//! body to `corlith_db::testing::run`, which creates the database, runs the body, drops the
//! database (also when the body panics) and then re-raises any panic.
//!
//! [`Db`]: https://docs.rs/corlith-db

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{ItemFn, ReturnType};

#[proc_macro_attribute]
pub fn test(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand(attr.into(), item.into()).into()
}

/// The attribute's logic on `proc_macro2` tokens, so it can be unit tested.
fn expand(attr: TokenStream2, item: TokenStream2) -> TokenStream2 {
    match try_expand(attr, item) {
        Ok(tokens) => tokens,
        Err(error) => error.to_compile_error(),
    }
}

fn try_expand(attr: TokenStream2, item: TokenStream2) -> syn::Result<TokenStream2> {
    if !attr.is_empty() {
        return Err(syn::Error::new_spanned(
            attr,
            "#[corlith_db::test] takes no arguments; the backend comes from TEST_DATABASE_URL",
        ));
    }
    let function: ItemFn = syn::parse2(item)?;
    let signature = &function.sig;
    if signature.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            signature.fn_token,
            "a database test must be `async fn`",
        ));
    }
    if !signature.generics.params.is_empty() || signature.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &signature.generics,
            "a database test cannot be generic",
        ));
    }
    if signature.inputs.len() != 1 {
        return Err(syn::Error::new_spanned(
            &signature.inputs,
            "a database test takes exactly one argument: the `Db`",
        ));
    }
    if let ReturnType::Type(_, ty) = &signature.output {
        return Err(syn::Error::new_spanned(ty, "a database test returns `()`"));
    }

    let attrs = &function.attrs;
    let vis = &function.vis;
    let name = &signature.ident;
    let inputs = &signature.inputs;
    let body = &function.block;
    Ok(quote! {
        #[::core::prelude::v1::test]
        #(#attrs)*
        #vis fn #name() {
            async fn body(#inputs) #body
            ::corlith_db::testing::run(::core::stringify!(#name), body)
                .expect("the database test harness failed");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::expand;
    use proc_macro2::TokenStream as TokenStream2;
    use quote::quote;

    fn expanded(attr: TokenStream2, item: TokenStream2) -> String {
        expand(attr, item).to_string()
    }

    #[test]
    fn wraps_the_body_in_a_plain_test_that_calls_the_harness() {
        let out = expanded(
            quote!(),
            quote! {
                /// Docs survive.
                #[ignore]
                async fn stores(db: Db) { assert!(true); }
            },
        );
        assert!(
            out.contains("# [:: core :: prelude :: v1 :: test]"),
            "{out}"
        );
        assert!(out.contains("# [ignore]"), "{out}");
        assert!(out.contains("fn stores ()"), "{out}");
        assert!(out.contains("async fn body (db : Db)"), "{out}");
        assert!(
            out.contains(
                ":: corlith_db :: testing :: run (:: core :: stringify ! (stores) , body)"
            ),
            "{out}"
        );
    }

    #[test]
    fn rejects_what_it_cannot_run() {
        let cases = [
            (
                quote!(postgres),
                quote!(
                    async fn t(db: Db) {}
                ),
                "takes no arguments",
            ),
            (
                quote!(),
                quote!(
                    fn t(db: Db) {}
                ),
                "must be `async fn`",
            ),
            (
                quote!(),
                quote!(
                    async fn t<T>(db: Db) {}
                ),
                "cannot be generic",
            ),
            (
                quote!(),
                quote!(
                    async fn t() {}
                ),
                "exactly one argument",
            ),
            (
                quote!(),
                quote!(
                    async fn t(a: Db, b: Db) {}
                ),
                "exactly one argument",
            ),
            (
                quote!(),
                quote!(
                    async fn t(db: Db) -> u8 {
                        1
                    }
                ),
                "returns `()`",
            ),
            (
                quote!(),
                quote!(
                    struct NotAFunction;
                ),
                "expected",
            ),
        ];
        for (attr, item, message) in cases {
            let out = expanded(attr, item);
            assert!(out.contains("compile_error"), "{out}");
            assert!(out.contains(message), "{message}: {out}");
        }
    }
}
