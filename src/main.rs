//! Ling: a language for making programming languages.
//!
//! A definition goes through `definition` and `syntax::grammar`. A program goes through
//! `syntax::parse`, `meaning` (what each piece means), `typing` (names and types), `optimize`
//! (the optimizations of the language) and `codegen` (LLVM). `driver` connects these steps, and
//! `cli` has the commands.
mod cli;
mod codegen;
mod definition;
mod diag;
mod driver;
mod meaning;
mod optimize;
mod syntax;
mod typing;

fn main() {
    // programs can be nested deeply, and the compiler follows them
    let code = std::thread::Builder::new()
        .stack_size(1 << 29)
        .spawn(cli::main)
        .unwrap()
        .join()
        .unwrap_or(101);
    std::process::exit(code)
}
