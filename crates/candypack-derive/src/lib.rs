//! Zero-dependency derive macros for CandyPack (`CandyPack`, `Pack`, `Unpack`).

mod codegen;
mod parse;

use proc_macro::TokenStream;

#[proc_macro_derive(CandyPack, attributes(pack))]
pub fn derive_candypack(input: TokenStream) -> TokenStream {
    expand(input, true, true)
}

#[proc_macro_derive(Pack, attributes(pack))]
pub fn derive_pack(input: TokenStream) -> TokenStream {
    expand(input, true, false)
}

#[proc_macro_derive(Unpack, attributes(pack))]
pub fn derive_unpack(input: TokenStream) -> TokenStream {
    expand(input, false, true)
}

fn expand(input: TokenStream, do_pack: bool, do_unpack: bool) -> TokenStream {
    match parse::parse_item(input) {
        Ok(item) => match codegen::generate(&item, do_pack, do_unpack) {
            Ok(code) => code.parse().unwrap_or_else(|e| {
                compile_err(&format!("candypack-derive internal codegen error: {e}"))
            }),
            Err(msg) => compile_err(&msg),
        },
        Err(msg) => compile_err(&msg),
    }
}

fn compile_err(msg: &str) -> TokenStream {
    let escaped = msg.replace('\\', "\\\\").replace('"', "\\\"");
    format!("compile_error!(\"{escaped}\");").parse().unwrap()
}
